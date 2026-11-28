//! Module-shape caps: refuse unusual WebAssembly before a compiler ever sees it.
//!
//! Wasmtime's 2026 Cranelift sandbox escapes needed extreme inputs: CVE-2026-115889 a function
//! with enough values to overflow 24-bit value numbers, CVE-2026-115893 a `br_table` with more
//! than ~256k targets. A home-automation plugin needs nothing close to those shapes, so Runewatt
//! checks every component's structure with a streaming parser (no compilation) at pack, install
//! and load time, against caps far below what wasmtime accepts. Whole classes of compiler bugs
//! that need giant functions, huge jump tables, deep nesting or enormous type/import counts are
//! then unreachable, whatever the wasmtime version.
//!
//! The check is linear in the input size (one pass of `wasmparser`, including the operators of
//! every function body) and the input is capped first ([`ShapeLimits::max_component_bytes`]).
//! It is not a validator: wasmtime still validates everything it compiles.
//!
//! Defaults have generous headroom over real plugins (see `docs/security.md` for the measured
//! example plugins). A host may only tighten them: [`ShapeLimits::clamp_to`].

use serde::{Deserialize, Serialize};
use wasmparser::{Encoding, Operator, Parser, Payload};

/// Structural caps for one component (and every core module nested in it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShapeLimits {
    /// Size of the component binary.
    pub max_component_bytes: usize,
    /// Core modules embedded anywhere in the component.
    pub max_core_modules: usize,
    /// Nesting depth of components inside components.
    pub max_component_depth: usize,
    /// Imports or exports of the component itself (and of each nested component).
    pub max_component_imports: usize,
    pub max_component_exports: usize,
    /// Defined functions in one core module.
    pub max_functions: usize,
    /// Size of one function body, in bytes.
    pub max_function_body_bytes: usize,
    /// Declared locals of one function.
    pub max_locals: u64,
    /// Operators in one function (a proxy for the IR values a compiler must number).
    pub max_function_operators: usize,
    /// Total code-section bytes across all core modules.
    pub max_code_bytes: usize,
    /// Targets of one `br_table` (wasmtime's own cap is 65,520).
    pub max_br_table_targets: u32,
    /// Block/loop/if/try nesting depth inside one function.
    pub max_nesting_depth: usize,
    /// Imports or exports of one core module.
    pub max_imports: usize,
    pub max_exports: usize,
    /// Memories (imported + defined) of one core module.
    pub max_memories: usize,
    /// Tables (imported + defined) of one core module.
    pub max_tables: usize,
    /// Types in one core module's type section.
    pub max_types: usize,
    /// Globals (imported + defined) of one core module.
    pub max_globals: usize,
    /// Data segments and total data bytes in one core module.
    pub max_data_segments: usize,
    pub max_data_bytes: usize,
    /// Element segments of one core module.
    pub max_element_segments: usize,
}

impl Default for ShapeLimits {
    /// Sized against real components (measured in `docs/security.md`, "Module-shape caps"):
    /// the Rust example plugins, and minimal Runewatt plugins built with componentize-py
    /// (18.4 MB, embeds CPython), ComponentizeJS (11.7 MB, StarlingMonkey) and componentize-qjs.
    /// Each default is at least ~2x the largest measured value, so polyglot plugins fit, while
    /// the per-function caps stay orders of magnitude below the 2026 CVE shapes (16,384 vs
    /// ~256k `br_table` targets; 1M operators vs the 2^24 values that overflowed Cranelift).
    fn default() -> Self {
        ShapeLimits {
            max_component_bytes: 48 << 20,
            max_core_modules: 64,
            max_component_depth: 8,
            max_component_imports: 512,
            max_component_exports: 512,
            max_functions: 60_000,
            max_function_body_bytes: 2 << 20,
            max_locals: 8_192,
            max_function_operators: 1_000_000,
            max_code_bytes: 32 << 20,
            max_br_table_targets: 16_384,
            max_nesting_depth: 4_096,
            max_imports: 4_096,
            max_exports: 8_192,
            max_memories: 2,
            max_tables: 8,
            max_types: 4_096,
            max_globals: 4_096,
            max_data_segments: 32_768,
            max_data_bytes: 32 << 20,
            max_element_segments: 1_024,
        }
    }
}

impl ShapeLimits {
    /// `self`, but never looser than `ceiling` on any cap: host policies can only tighten the
    /// built-in defaults.
    pub fn clamp_to(&self, ceiling: &ShapeLimits) -> ShapeLimits {
        ShapeLimits {
            max_component_bytes: self.max_component_bytes.min(ceiling.max_component_bytes),
            max_core_modules: self.max_core_modules.min(ceiling.max_core_modules),
            max_component_depth: self.max_component_depth.min(ceiling.max_component_depth),
            max_component_imports: self.max_component_imports.min(ceiling.max_component_imports),
            max_component_exports: self.max_component_exports.min(ceiling.max_component_exports),
            max_functions: self.max_functions.min(ceiling.max_functions),
            max_function_body_bytes: self.max_function_body_bytes.min(ceiling.max_function_body_bytes),
            max_locals: self.max_locals.min(ceiling.max_locals),
            max_function_operators: self.max_function_operators.min(ceiling.max_function_operators),
            max_code_bytes: self.max_code_bytes.min(ceiling.max_code_bytes),
            max_br_table_targets: self.max_br_table_targets.min(ceiling.max_br_table_targets),
            max_nesting_depth: self.max_nesting_depth.min(ceiling.max_nesting_depth),
            max_imports: self.max_imports.min(ceiling.max_imports),
            max_exports: self.max_exports.min(ceiling.max_exports),
            max_memories: self.max_memories.min(ceiling.max_memories),
            max_tables: self.max_tables.min(ceiling.max_tables),
            max_types: self.max_types.min(ceiling.max_types),
            max_globals: self.max_globals.min(ceiling.max_globals),
            max_data_segments: self.max_data_segments.min(ceiling.max_data_segments),
            max_data_bytes: self.max_data_bytes.min(ceiling.max_data_bytes),
            max_element_segments: self.max_element_segments.min(ceiling.max_element_segments),
        }
    }
}

/// The largest value of each measured quantity seen in one component.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ShapeReport {
    pub component_bytes: usize,
    pub core_modules: usize,
    pub component_depth: usize,
    pub component_imports: usize,
    pub component_exports: usize,
    pub functions: usize,
    pub function_body_bytes: usize,
    pub locals: u64,
    pub function_operators: usize,
    pub code_bytes: usize,
    pub br_table_targets: u32,
    pub nesting_depth: usize,
    pub imports: usize,
    pub exports: usize,
    pub memories: usize,
    pub tables: usize,
    pub types: usize,
    pub globals: usize,
    pub data_segments: usize,
    pub data_bytes: usize,
    pub element_segments: usize,
}

/// Why a component was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShapeError {
    #[error("not a WebAssembly component: {0}")]
    NotComponent(String),
    #[error("malformed WebAssembly: {0}")]
    Malformed(String),
    #[error("{what} is {actual}, over the limit of {limit}")]
    Limit { what: &'static str, actual: u64, limit: u64 },
}

#[derive(Default)]
struct ModuleCounts {
    functions: usize,
    imports: usize,
    exports: usize,
    memories: usize,
    tables: usize,
    types: usize,
    globals: usize,
    data_segments: usize,
    data_bytes: usize,
    element_segments: usize,
}

#[derive(Default)]
struct ComponentCounts {
    imports: usize,
    exports: usize,
}

enum Frame {
    Module(ModuleCounts),
    Component(ComponentCounts),
}

fn over(what: &'static str, actual: impl TryInto<u64>, limit: impl TryInto<u64>) -> Result<(), ShapeError> {
    let actual = actual.try_into().unwrap_or(u64::MAX);
    let limit = limit.try_into().unwrap_or(u64::MAX);
    if actual > limit { Err(ShapeError::Limit { what, actual, limit }) } else { Ok(()) }
}

fn bad(e: wasmparser::BinaryReaderError) -> ShapeError {
    ShapeError::Malformed(e.message().to_string())
}

/// Check `bytes` (a component) against `limits`, returning what was measured.
///
/// Refuses core modules (plugins must be components) and anything malformed enough that the
/// streaming parser can't read it.
pub fn check_component(bytes: &[u8], limits: &ShapeLimits) -> Result<ShapeReport, ShapeError> {
    let mut r = ShapeReport { component_bytes: bytes.len(), ..Default::default() };
    over("component size (bytes)", bytes.len(), limits.max_component_bytes)?;
    let mut stack: Vec<Frame> = Vec::new();
    let mut component_depth = 0usize;
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(bad)?;
        match payload {
            Payload::Version { encoding, .. } => {
                if stack.is_empty() && encoding != Encoding::Component {
                    return Err(ShapeError::NotComponent("top level is a core module".into()));
                }
                match encoding {
                    Encoding::Component => {
                        component_depth += 1;
                        r.component_depth = r.component_depth.max(component_depth);
                        over("component nesting depth", component_depth, limits.max_component_depth)?;
                        stack.push(Frame::Component(ComponentCounts::default()));
                    }
                    Encoding::Module => {
                        r.core_modules += 1;
                        over("core modules", r.core_modules, limits.max_core_modules)?;
                        stack.push(Frame::Module(ModuleCounts::default()));
                    }
                }
            }
            Payload::End(_) => match stack.pop() {
                Some(Frame::Component(_)) => component_depth -= 1,
                Some(Frame::Module(_)) => {}
                None => return Err(ShapeError::Malformed("unbalanced end".into())),
            },
            Payload::ComponentImportSection(s) => {
                if let Some(Frame::Component(c)) = stack.last_mut() {
                    c.imports += s.count() as usize;
                    r.component_imports = r.component_imports.max(c.imports);
                    over("component imports", c.imports, limits.max_component_imports)?;
                }
            }
            Payload::ComponentExportSection(s) => {
                if let Some(Frame::Component(c)) = stack.last_mut() {
                    c.exports += s.count() as usize;
                    r.component_exports = r.component_exports.max(c.exports);
                    over("component exports", c.exports, limits.max_component_exports)?;
                }
            }
            Payload::TypeSection(s) => {
                let m = module(&mut stack)?;
                // Count every type in every rec group, not just the groups.
                for group in s {
                    let group = group.map_err(bad)?;
                    m.types += group.types().len();
                    r.types = r.types.max(m.types);
                    over("types in a module", m.types, limits.max_types)?;
                }
            }
            Payload::ImportSection(s) => {
                let m = module(&mut stack)?;
                for imp in s.into_imports() {
                    let imp = imp.map_err(bad)?;
                    m.imports += 1;
                    match imp.ty {
                        wasmparser::TypeRef::Memory(_) => m.memories += 1,
                        wasmparser::TypeRef::Table(_) => m.tables += 1,
                        wasmparser::TypeRef::Global(_) => m.globals += 1,
                        _ => {}
                    }
                }
                r.imports = r.imports.max(m.imports);
                over("imports of a module", m.imports, limits.max_imports)?;
                check_module_counts(m, &mut r, limits)?;
            }
            Payload::ExportSection(s) => {
                let m = module(&mut stack)?;
                m.exports += s.count() as usize;
                r.exports = r.exports.max(m.exports);
                over("exports of a module", m.exports, limits.max_exports)?;
            }
            Payload::MemorySection(s) => {
                let m = module(&mut stack)?;
                m.memories += s.count() as usize;
                check_module_counts(m, &mut r, limits)?;
            }
            Payload::TableSection(s) => {
                let m = module(&mut stack)?;
                m.tables += s.count() as usize;
                check_module_counts(m, &mut r, limits)?;
            }
            Payload::GlobalSection(s) => {
                let m = module(&mut stack)?;
                m.globals += s.count() as usize;
                check_module_counts(m, &mut r, limits)?;
            }
            Payload::ElementSection(s) => {
                let m = module(&mut stack)?;
                m.element_segments += s.count() as usize;
                r.element_segments = r.element_segments.max(m.element_segments);
                over("element segments", m.element_segments, limits.max_element_segments)?;
            }
            Payload::DataSection(s) => {
                let m = module(&mut stack)?;
                for d in s {
                    let d = d.map_err(bad)?;
                    m.data_segments += 1;
                    m.data_bytes = m.data_bytes.saturating_add(d.data.len());
                    r.data_segments = r.data_segments.max(m.data_segments);
                    r.data_bytes = r.data_bytes.max(m.data_bytes);
                    over("data segments", m.data_segments, limits.max_data_segments)?;
                    over("data bytes in a module", m.data_bytes, limits.max_data_bytes)?;
                }
            }
            Payload::CodeSectionStart { size, .. } => {
                module(&mut stack)?;
                r.code_bytes = r.code_bytes.saturating_add(size as usize);
                over("total code size (bytes)", r.code_bytes, limits.max_code_bytes)?;
            }
            Payload::CodeSectionEntry(body) => {
                let m = module(&mut stack)?;
                m.functions += 1;
                r.functions = r.functions.max(m.functions);
                over("functions in a module", m.functions, limits.max_functions)?;
                check_body(&body, &mut r, limits)?;
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(ShapeError::Malformed("truncated component".into()));
    }
    Ok(r)
}

fn module(stack: &mut [Frame]) -> Result<&mut ModuleCounts, ShapeError> {
    match stack.last_mut() {
        Some(Frame::Module(m)) => Ok(m),
        _ => Err(ShapeError::Malformed("core section outside a core module".into())),
    }
}

fn check_module_counts(m: &ModuleCounts, r: &mut ShapeReport, limits: &ShapeLimits) -> Result<(), ShapeError> {
    r.memories = r.memories.max(m.memories);
    r.tables = r.tables.max(m.tables);
    r.globals = r.globals.max(m.globals);
    over("memories in a module", m.memories, limits.max_memories)?;
    over("tables in a module", m.tables, limits.max_tables)?;
    over("globals in a module", m.globals, limits.max_globals)
}

fn check_body(
    body: &wasmparser::FunctionBody<'_>,
    r: &mut ShapeReport,
    limits: &ShapeLimits,
) -> Result<(), ShapeError> {
    let range = body.range();
    let size = (range.end - range.start) as usize;
    r.function_body_bytes = r.function_body_bytes.max(size);
    over("function body size (bytes)", size, limits.max_function_body_bytes)?;

    let mut locals: u64 = 0;
    for l in body.get_locals_reader().map_err(bad)? {
        let (count, _) = l.map_err(bad)?;
        locals = locals.saturating_add(count as u64);
        // Check as we go: a body can declare 2^32 locals in a few bytes.
        over("locals in a function", locals, limits.max_locals)?;
    }
    r.locals = r.locals.max(locals);

    let mut ops = body.get_operators_reader().map_err(bad)?;
    let (mut depth, mut count) = (0usize, 0usize);
    while !ops.eof() {
        let op = ops.read().map_err(bad)?;
        count += 1;
        if count > limits.max_function_operators {
            return over("operators in a function", count, limits.max_function_operators);
        }
        match op {
            Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::If { .. }
            | Operator::TryTable { .. }
            | Operator::Try { .. } => {
                depth += 1;
                r.nesting_depth = r.nesting_depth.max(depth);
                over("block nesting depth", depth, limits.max_nesting_depth)?;
            }
            Operator::End => depth = depth.saturating_sub(1),
            Operator::BrTable { targets } => {
                let n = targets.len();
                r.br_table_targets = r.br_table_targets.max(n);
                over("br_table targets", n, limits.max_br_table_targets)?;
            }
            _ => {}
        }
    }
    r.function_operators = r.function_operators.max(count);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{
        CodeSection, Component, ConstExpr, DataSection, EntityType, ExportKind, ExportSection, Function,
        FunctionSection, GlobalSection, GlobalType, ImportSection, Instruction, MemorySection, MemoryType, Module,
        ModuleSection, RefType, TableSection, TableType, TypeSection, ValType,
    };

    fn component_of(module: &Module) -> Vec<u8> {
        let mut c = Component::new();
        c.section(&ModuleSection(module));
        c.finish()
    }

    /// One function `() -> ()` whose body is `f(&mut Function)`.
    fn module_with_body(locals: Vec<(u32, ValType)>, body: impl FnOnce(&mut Function)) -> Module {
        let mut m = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([], []);
        m.section(&types);
        let mut funcs = FunctionSection::new();
        funcs.function(0);
        m.section(&funcs);
        let mut code = CodeSection::new();
        let mut f = Function::new(locals);
        body(&mut f);
        f.instruction(&Instruction::End);
        code.function(&f);
        m.section(&code);
        m
    }

    fn refused(bytes: &[u8], what: &str) {
        match check_component(bytes, &ShapeLimits::default()) {
            Err(ShapeError::Limit { what: w, .. }) => assert!(w.contains(what), "refused for {w:?}, expected {what:?}"),
            other => panic!("expected a {what:?} limit error, got {other:?}"),
        }
    }

    #[test]
    fn small_component_passes_and_is_measured() {
        let m = module_with_body(vec![(3, ValType::I32)], |f| {
            f.instruction(&Instruction::Block(wasm_encoder::BlockType::Empty));
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::BrTable(vec![0, 0].into(), 0));
            f.instruction(&Instruction::End);
        });
        let r = check_component(&component_of(&m), &ShapeLimits::default()).unwrap();
        assert_eq!((r.core_modules, r.functions, r.locals, r.br_table_targets, r.nesting_depth), (1, 1, 3, 2, 1));
    }

    #[test]
    fn core_modules_and_garbage_are_refused() {
        let m = module_with_body(vec![], |_| {});
        let mut bytes = component_of(&m);
        assert!(matches!(check_component(&m.finish(), &ShapeLimits::default()), Err(ShapeError::NotComponent(_))));
        bytes.truncate(bytes.len() - 3);
        assert!(check_component(&bytes, &ShapeLimits::default()).is_err());
        assert!(check_component(b"\0asm\x0d\0\x01\0garbage", &ShapeLimits::default()).is_err());
    }

    #[test]
    fn huge_br_table_is_refused() {
        // The CVE-2026-115893 shape needed > ~256k targets; we stop at 16,384.
        let targets: Vec<u32> = vec![0; 17_000];
        let m = module_with_body(vec![], |f| {
            f.instruction(&Instruction::Block(wasm_encoder::BlockType::Empty));
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::BrTable(targets.into(), 0));
            f.instruction(&Instruction::End);
        });
        refused(&component_of(&m), "br_table");
    }

    #[test]
    fn too_many_locals_is_refused_without_iterating_them() {
        // One local declaration of 2^31 i64s is a handful of bytes.
        let m = module_with_body(vec![(1 << 31, ValType::I64)], |_| {});
        refused(&component_of(&m), "locals");
    }

    #[test]
    fn deep_nesting_is_refused() {
        let m = module_with_body(vec![], |f| {
            for _ in 0..4_200 {
                f.instruction(&Instruction::Block(wasm_encoder::BlockType::Empty));
            }
            for _ in 0..4_200 {
                f.instruction(&Instruction::End);
            }
        });
        refused(&component_of(&m), "nesting");
    }

    #[test]
    fn huge_function_is_refused() {
        // Many values in one function: the CVE-2026-115889 shape.
        let m = module_with_body(vec![], |f| {
            for _ in 0..1_000_001 {
                f.instruction(&Instruction::Nop);
            }
        });
        refused(&component_of(&m), "operators");
        let limits = ShapeLimits { max_function_operators: usize::MAX, ..Default::default() };
        let m = module_with_body(vec![], |f| {
            for _ in 0..2_200_000 {
                f.instruction(&Instruction::Nop);
            }
        });
        assert!(
            matches!(check_component(&component_of(&m), &limits), Err(ShapeError::Limit { what, .. }) if what.contains("function body"))
        );
    }

    #[test]
    fn too_many_functions_and_types_are_refused() {
        let mut m = Module::new();
        let mut types = TypeSection::new();
        for _ in 0..4_100 {
            types.ty().function([], []);
        }
        m.section(&types);
        refused(&component_of(&m), "types");

        let n = 60_001;
        let mut m = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([], []);
        m.section(&types);
        let mut funcs = FunctionSection::new();
        let mut code = CodeSection::new();
        for _ in 0..n {
            funcs.function(0);
            let mut f = Function::new([]);
            f.instruction(&Instruction::End);
            code.function(&f);
        }
        m.section(&funcs);
        m.section(&code);
        refused(&component_of(&m), "functions");
    }

    #[test]
    fn imports_exports_memories_tables_globals_data_are_capped() {
        // imports
        let mut m = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([], []);
        m.section(&types);
        let mut imps = ImportSection::new();
        for i in 0..4_097 {
            imps.import("env", &format!("f{i}"), EntityType::Function(0));
        }
        m.section(&imps);
        refused(&component_of(&m), "imports of a module");

        // exports
        let mut m = Module::new();
        let mut globals = GlobalSection::new();
        globals.global(GlobalType { val_type: ValType::I32, mutable: false, shared: false }, &ConstExpr::i32_const(0));
        m.section(&globals);
        let mut exps = ExportSection::new();
        for i in 0..8_193 {
            exps.export(&format!("g{i}"), ExportKind::Global, 0);
        }
        m.section(&exps);
        refused(&component_of(&m), "exports of a module");

        // memories
        let mut m = Module::new();
        let mut mems = MemorySection::new();
        for _ in 0..3 {
            mems.memory(MemoryType { minimum: 1, maximum: None, memory64: false, shared: false, page_size_log2: None });
        }
        m.section(&mems);
        refused(&component_of(&m), "memories");

        // tables
        let mut m = Module::new();
        let mut tables = TableSection::new();
        for _ in 0..9 {
            tables.table(TableType {
                element_type: RefType::FUNCREF,
                minimum: 0,
                maximum: None,
                table64: false,
                shared: false,
            });
        }
        m.section(&tables);
        refused(&component_of(&m), "tables");

        // globals
        let mut m = Module::new();
        let mut globals = GlobalSection::new();
        for _ in 0..4_097 {
            globals
                .global(GlobalType { val_type: ValType::I32, mutable: false, shared: false }, &ConstExpr::i32_const(0));
        }
        m.section(&globals);
        refused(&component_of(&m), "globals");

        // data bytes
        let mut m = Module::new();
        let mut mems = MemorySection::new();
        mems.memory(MemoryType { minimum: 1, maximum: None, memory64: false, shared: false, page_size_log2: None });
        m.section(&mems);
        let mut data = DataSection::new();
        data.passive(vec![0u8; (32 << 20) + 1]);
        m.section(&data);
        refused(&component_of(&m), "data bytes");
    }

    #[test]
    fn too_many_core_modules_and_deep_components_are_refused() {
        let empty = Module::new();
        let mut c = Component::new();
        for _ in 0..65 {
            c.section(&ModuleSection(&empty));
        }
        refused(&c.finish(), "core modules");

        let mut inner = Component::new();
        for _ in 0..9 {
            let mut outer = Component::new();
            outer.section(&wasm_encoder::NestedComponentSection(&inner));
            inner = outer;
        }
        refused(&inner.finish(), "component nesting");
    }

    #[test]
    fn hosts_can_only_tighten() {
        let loose = ShapeLimits { max_br_table_targets: 1_000_000, max_functions: 10, ..Default::default() };
        let c = loose.clamp_to(&ShapeLimits::default());
        assert_eq!(c.max_br_table_targets, ShapeLimits::default().max_br_table_targets);
        assert_eq!(c.max_functions, 10);
    }

    #[test]
    fn oversized_input_is_refused_before_parsing() {
        let limits = ShapeLimits { max_component_bytes: 16, ..Default::default() };
        refused_with(&[0u8; 17], &limits, "component size");
    }

    fn refused_with(bytes: &[u8], limits: &ShapeLimits, what: &str) {
        assert!(matches!(check_component(bytes, limits), Err(ShapeError::Limit { what: w, .. }) if w.contains(what)));
    }
}
