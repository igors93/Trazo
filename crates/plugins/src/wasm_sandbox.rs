//! Pure-Rust sandboxed WebAssembly binary validator and fuel-metered
//! bytecode interpreter for Trazo plugins (`ROADMAP T-51`, Phase 6.7).
//!
//! Zero `unsafe` code, zero third-party runtime dependencies:
//! - Validates standard WebAssembly 1.0 binary magic (`\0asm`) and version (`1`)
//! - Parses Type, Import, Function, Memory, Export, Code, and Data sections
//! - Enforces capability isolation: rejects unauthorized host imports, caps
//!   linear memory to `MAX_MEMORY_PAGES` (1 MiB), and meters execution fuel
//!   (`MAX_FUEL_OPS`) so hostile or infinite-loop modules terminate safely.

/// Maximum linear memory pages allowed inside the plugin sandbox (16 * 64 KiB = 1 MiB).
pub const MAX_MEMORY_PAGES: u32 = 16;
/// Maximum bytecode instructions executed per plugin invocation.
pub const MAX_FUEL_OPS: u64 = 100_000;
/// Size of one WebAssembly memory page in bytes.
const PAGE_BYTES: usize = 65_536;

/// Metadata summary extracted from a validated WebAssembly binary module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmModuleInfo {
    pub exported_functions: Vec<String>,
    pub initial_memory_pages: u32,
    pub code_bodies: usize,
}

#[derive(Clone, Debug)]
struct FuncType {
    param_count: usize,
    result_count: usize,
}

/// Validated, sandboxed WebAssembly module ready for deterministic execution.
#[derive(Clone, Debug)]
pub struct WasmModule {
    types: Vec<FuncType>,
    func_type_indices: Vec<usize>,
    exports: Vec<(String, u8, u32)>,
    bodies: Vec<(Vec<u8>, usize)>, // (instructions, extra_locals)
    data_segments: Vec<(usize, Vec<u8>)>,
    initial_pages: u32,
}

impl WasmModule {
    /// Parses and validates a WebAssembly 1.0 binary module under Trazo's sandbox policy.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 8 || &bytes[0..4] != b"\0asm" {
            return Err("Arquivo WASM inválido: cabeçalho mágico '\\0asm' ausente.".to_owned());
        }
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != 1 {
            return Err(format!(
                "Versão WASM não suportada: {version} (esperado 1)."
            ));
        }

        let mut cursor = 8usize;
        let mut types = Vec::new();
        let mut func_type_indices = Vec::new();
        let mut exports = Vec::new();
        let mut bodies = Vec::new();
        let mut data_segments = Vec::new();
        let mut initial_pages = 1u32;

        while cursor < bytes.len() {
            let section_id = read_u8(bytes, &mut cursor)?;
            let section_len = read_leb_u32(bytes, &mut cursor)? as usize;
            let section_end = cursor
                .checked_add(section_len)
                .ok_or_else(|| "Tamanho de seção WASM inválido (overflow).".to_owned())?;
            if section_end > bytes.len() {
                return Err("Seção WASM truncada.".to_owned());
            }
            let slice = &bytes[cursor..section_end];
            let mut sc = 0usize;

            match section_id {
                // Type section (1)
                1 => {
                    let count = read_leb_u32(slice, &mut sc)? as usize;
                    for _ in 0..count {
                        let tag = read_u8(slice, &mut sc)?;
                        if tag != 0x60 {
                            return Err(format!("Tag de tipo WASM inválida: 0x{tag:02x}."));
                        }
                        let params = read_leb_u32(slice, &mut sc)? as usize;
                        sc = sc
                            .checked_add(params)
                            .filter(|&p| p <= slice.len())
                            .ok_or_else(|| "Parâmetros de função WASM truncados.".to_owned())?;
                        let results = read_leb_u32(slice, &mut sc)? as usize;
                        sc = sc
                            .checked_add(results)
                            .filter(|&p| p <= slice.len())
                            .ok_or_else(|| "Resultados de função WASM truncados.".to_owned())?;
                        types.push(FuncType {
                            param_count: params,
                            result_count: results,
                        });
                    }
                }
                // Import section (2): strictly deny external host imports inside pure sandbox.
                2 => {
                    let count = read_leb_u32(slice, &mut sc)?;
                    if count > 0 {
                        return Err(format!(
                            "Sandbox WASM bloqueou {count} import(s) externos não autorizados."
                        ));
                    }
                }
                // Function section (3)
                3 => {
                    let count = read_leb_u32(slice, &mut sc)? as usize;
                    for _ in 0..count {
                        let type_idx = read_leb_u32(slice, &mut sc)? as usize;
                        if type_idx >= types.len() {
                            return Err("Índice de tipo WASM fora dos limites.".to_owned());
                        }
                        func_type_indices.push(type_idx);
                    }
                }
                // Memory section (5)
                5 => {
                    let count = read_leb_u32(slice, &mut sc)? as usize;
                    if count > 1 {
                        return Err("Sandbox WASM permite no máximo 1 memória linear.".to_owned());
                    }
                    if count == 1 {
                        let flags = read_u8(slice, &mut sc)?;
                        let min_pages = read_leb_u32(slice, &mut sc)?;
                        if min_pages > MAX_MEMORY_PAGES {
                            return Err(format!(
                                "Memória WASM excede limite do sandbox ({min_pages} > {MAX_MEMORY_PAGES} páginas)."
                            ));
                        }
                        if flags & 0x01 != 0 {
                            let max_pages = read_leb_u32(slice, &mut sc)?;
                            if max_pages < min_pages {
                                return Err("Limites de memória WASM inconsistentes.".to_owned());
                            }
                        }
                        initial_pages = min_pages.max(1);
                    }
                }
                // Export section (7)
                7 => {
                    let count = read_leb_u32(slice, &mut sc)? as usize;
                    for _ in 0..count {
                        let name = read_str(slice, &mut sc)?;
                        let kind = read_u8(slice, &mut sc)?;
                        let index = read_leb_u32(slice, &mut sc)?;
                        exports.push((name, kind, index));
                    }
                }
                // Code section (10)
                10 => {
                    let count = read_leb_u32(slice, &mut sc)? as usize;
                    for _ in 0..count {
                        let body_len = read_leb_u32(slice, &mut sc)? as usize;
                        let body_end = sc
                            .checked_add(body_len)
                            .filter(|&e| e <= slice.len())
                            .ok_or_else(|| "Corpo de função WASM truncado.".to_owned())?;
                        let body = &slice[sc..body_end];
                        let mut bc = 0usize;
                        let local_decls = read_leb_u32(body, &mut bc)? as usize;
                        let mut extra_locals = 0usize;
                        for _ in 0..local_decls {
                            let n = read_leb_u32(body, &mut bc)? as usize;
                            let _val_type = read_u8(body, &mut bc)?;
                            extra_locals = extra_locals.saturating_add(n);
                        }
                        bodies.push((body[bc..].to_vec(), extra_locals));
                        sc = body_end;
                    }
                }
                // Data section (11)
                11 => {
                    let count = read_leb_u32(slice, &mut sc)? as usize;
                    for _ in 0..count {
                        let mode = read_leb_u32(slice, &mut sc)?;
                        if mode == 0 {
                            // Expect simple `i32.const <offset> end` init expr.
                            let op = read_u8(slice, &mut sc)?;
                            if op != 0x41 {
                                return Err(
                                    "Expressão de segmento Data WASM não suportada.".to_owned()
                                );
                            }
                            let offset = read_leb_i32(slice, &mut sc)? as usize;
                            let end_op = read_u8(slice, &mut sc)?;
                            if end_op != 0x0B {
                                return Err("Falta `end` no segmento Data WASM.".to_owned());
                            }
                            let data_len = read_leb_u32(slice, &mut sc)? as usize;
                            let data_end =
                                sc.checked_add(data_len)
                                    .filter(|&e| e <= slice.len())
                                    .ok_or_else(|| "Segmento Data WASM truncado.".to_owned())?;
                            data_segments.push((offset, slice[sc..data_end].to_vec()));
                            sc = data_end;
                        }
                    }
                }
                // Custom (0) or optional sections skipped safely.
                _ => {}
            }
            cursor = section_end;
        }

        if func_type_indices.len() != bodies.len() {
            return Err("Contagem de funções e corpos WASM divergente.".to_owned());
        }

        Ok(Self {
            types,
            func_type_indices,
            exports,
            bodies,
            data_segments,
            initial_pages,
        })
    }

    pub fn info(&self) -> WasmModuleInfo {
        let exported_functions = self
            .exports
            .iter()
            .filter(|(_, kind, _)| *kind == 0)
            .map(|(name, _, _)| name.clone())
            .collect();
        WasmModuleInfo {
            exported_functions,
            initial_memory_pages: self.initial_pages,
            code_bodies: self.bodies.len(),
        }
    }

    /// Executes an exported `i32` function inside the fuel-metered sandbox.
    pub fn call_i32(&self, export_name: &str, args: &[i32]) -> Result<i32, String> {
        let func_idx = self
            .exports
            .iter()
            .find(|(name, kind, _)| name == export_name && *kind == 0)
            .map(|(_, _, idx)| *idx as usize)
            .ok_or_else(|| {
                format!("Função exportada '{export_name}' não encontrada no módulo WASM.")
            })?;

        let type_idx = *self
            .func_type_indices
            .get(func_idx)
            .ok_or_else(|| "Índice de função WASM inválido.".to_owned())?;
        let sig = &self.types[type_idx];
        if args.len() != sig.param_count {
            return Err(format!(
                "'{export_name}' espera {} argumento(s), recebeu {}.",
                sig.param_count,
                args.len()
            ));
        }

        let (code, extra_locals) = self
            .bodies
            .get(func_idx)
            .ok_or_else(|| "Corpo de função WASM ausente.".to_owned())?;

        let mut memory = vec![0u8; self.initial_pages as usize * PAGE_BYTES];
        for (offset, data) in &self.data_segments {
            if let Some(end) = offset.checked_add(data.len())
                && end <= memory.len()
            {
                memory[*offset..end].copy_from_slice(data);
            }
        }

        let mut locals = Vec::with_capacity(args.len() + *extra_locals);
        locals.extend_from_slice(args);
        locals.resize(args.len() + *extra_locals, 0);

        let mut stack: Vec<i32> = Vec::new();
        let mut pc = 0usize;
        let mut fuel = MAX_FUEL_OPS;
        let mut loop_starts: Vec<usize> = Vec::new();

        while pc < code.len() {
            if fuel == 0 {
                return Err(format!(
                    "Sandbox WASM interrompeu execução: limite de combustível ({MAX_FUEL_OPS} ops) atingido."
                ));
            }
            fuel -= 1;
            let op = read_u8(code, &mut pc)?;
            match op {
                0x00 => return Err("WASM trap: unreachable.".to_owned()),
                0x01 => {} // nop
                0x03 => {
                    // loop <blocktype>
                    let _bt = read_u8(code, &mut pc)?;
                    loop_starts.push(pc);
                }
                0x0B => {
                    // end
                    if loop_starts.pop().is_none() {
                        break;
                    }
                }
                0x0C => {
                    // br <depth>
                    let depth = read_leb_u32(code, &mut pc)? as usize;
                    if depth == 0
                        && let Some(&target) = loop_starts.last()
                    {
                        pc = target;
                    }
                }
                0x0F => break, // return
                0x1A => {
                    // drop
                    stack.pop();
                }
                0x20 => {
                    // local.get
                    let idx = read_leb_u32(code, &mut pc)? as usize;
                    let val = *locals
                        .get(idx)
                        .ok_or_else(|| "Índice local WASM inválido.".to_owned())?;
                    stack.push(val);
                }
                0x21 => {
                    // local.set
                    let idx = read_leb_u32(code, &mut pc)? as usize;
                    let val = pop_i32(&mut stack)?;
                    let slot = locals
                        .get_mut(idx)
                        .ok_or_else(|| "Índice local WASM inválido.".to_owned())?;
                    *slot = val;
                }
                0x28 => {
                    // i32.load align offset
                    let _align = read_leb_u32(code, &mut pc)?;
                    let offset = read_leb_u32(code, &mut pc)? as usize;
                    let base = pop_i32(&mut stack)? as usize;
                    let addr = base
                        .checked_add(offset)
                        .filter(|&a| a + 4 <= memory.len())
                        .ok_or_else(|| "Leitura fora da memória linear WASM.".to_owned())?;
                    let val = i32::from_le_bytes([
                        memory[addr],
                        memory[addr + 1],
                        memory[addr + 2],
                        memory[addr + 3],
                    ]);
                    stack.push(val);
                }
                0x36 => {
                    // i32.store align offset
                    let _align = read_leb_u32(code, &mut pc)?;
                    let offset = read_leb_u32(code, &mut pc)? as usize;
                    let val = pop_i32(&mut stack)?;
                    let base = pop_i32(&mut stack)? as usize;
                    let addr = base
                        .checked_add(offset)
                        .filter(|&a| a + 4 <= memory.len())
                        .ok_or_else(|| "Escrita fora da memória linear WASM.".to_owned())?;
                    memory[addr..addr + 4].copy_from_slice(&val.to_le_bytes());
                }
                0x41 => {
                    // i32.const
                    let v = read_leb_i32(code, &mut pc)?;
                    stack.push(v);
                }
                0x46 => bin_op(&mut stack, |a, b| i32::from(a == b))?,
                0x47 => bin_op(&mut stack, |a, b| i32::from(a != b))?,
                0x48 => bin_op(&mut stack, |a, b| i32::from(a < b))?,
                0x4A => bin_op(&mut stack, |a, b| i32::from(a > b))?,
                0x6A => bin_op(&mut stack, i32::wrapping_add)?,
                0x6B => bin_op(&mut stack, i32::wrapping_sub)?,
                0x6C => bin_op(&mut stack, i32::wrapping_mul)?,
                0x6D => {
                    let b = pop_i32(&mut stack)?;
                    let a = pop_i32(&mut stack)?;
                    if b == 0 {
                        return Err("WASM trap: divisão por zero.".to_owned());
                    }
                    stack.push(a.wrapping_div(b));
                }
                other => {
                    return Err(format!(
                        "Instrução WASM não suportada no sandbox: 0x{other:02x}."
                    ));
                }
            }
        }

        if sig.result_count == 0 {
            Ok(0)
        } else {
            pop_i32(&mut stack)
        }
    }
}

fn pop_i32(stack: &mut Vec<i32>) -> Result<i32, String> {
    stack
        .pop()
        .ok_or_else(|| "Pilha WASM vazia (underflow).".to_owned())
}

fn bin_op<F: FnOnce(i32, i32) -> i32>(stack: &mut Vec<i32>, op: F) -> Result<(), String> {
    let b = pop_i32(stack)?;
    let a = pop_i32(stack)?;
    stack.push(op(a, b));
    Ok(())
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Result<u8, String> {
    let b = *bytes
        .get(*cursor)
        .ok_or_else(|| "Fim inesperado de bytecode WASM.".to_owned())?;
    *cursor += 1;
    Ok(b)
}

fn read_leb_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let byte = read_u8(bytes, cursor)?;
        result |= u32::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err("LEB128 u32 WASM inválido.".to_owned())
}

fn read_leb_i32(bytes: &[u8], cursor: &mut usize) -> Result<i32, String> {
    let mut result = 0i32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let byte = read_u8(bytes, cursor)?;
        result |= i32::from(byte & 0x7F) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 32 && (byte & 0x40) != 0 {
                result |= !0i32 << shift;
            }
            return Ok(result);
        }
    }
    Err("LEB128 i32 WASM inválido.".to_owned())
}

fn read_str(bytes: &[u8], cursor: &mut usize) -> Result<String, String> {
    let len = read_leb_u32(bytes, cursor)? as usize;
    let end = cursor
        .checked_add(len)
        .filter(|&e| e <= bytes.len())
        .ok_or_else(|| "String UTF-8 WASM truncada.".to_owned())?;
    let s = std::str::from_utf8(&bytes[*cursor..end])
        .map_err(|_| "String WASM não é UTF-8 válida.".to_owned())?
        .to_owned();
    *cursor = end;
    Ok(s)
}
