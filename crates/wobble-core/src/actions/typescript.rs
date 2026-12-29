use std::collections::BTreeSet;

use ts_rs::{Config, TypeVisitor, TS};

use super::{actions, Actions, BootRun, Input, Output, Run};

#[derive(Default)]
struct Write {
    imports: BTreeSet<String>,
    lines: Vec<String>,
}

struct Imports<'a>(&'a Config, &'a mut BTreeSet<String>);

impl TypeVisitor for Imports<'_> {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if T::output_path().is_some() {
            self.1.insert(T::ident(self.0));
        }
    }
}

impl Write {
    fn line<I: Input, O: Output>(&mut self, name: &str, send: &str) {
        let config = Config::from_env();
        let mut imports = Imports(&config, &mut self.imports);
        imports.visit::<I>();
        imports.visit::<O>();
        I::visit_generics(&mut imports);
        O::visit_generics(&mut imports);
        let (input, output) = (I::name(&config), O::name(&config));
        self.lines.push(format!(
            "\t{name}: (input: {input}, options?: CallOptions) => {send}<{output}>('{name}', input, options)"
        ));
    }
}

impl Actions for Write {
    fn boot_read<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.line::<I, O>(name, "call");
    }
    fn unlock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.line::<I, O>(name, "call");
    }
    fn app_lock<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.line::<I, O>(name, "call");
    }
    fn swap<I: Input, O: Output>(&mut self, name: &'static str, _: BootRun<I, O>) {
        self.line::<I, O>(name, "call");
    }
    fn read<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.line::<I, O>(name, "call");
    }
    fn save<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.line::<I, O>(name, "save");
    }
    fn change<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.line::<I, O>(name, "call");
    }
    fn replace<I: Input, O: Output>(&mut self, name: &'static str, _: Run<I, O>) {
        self.line::<I, O>(name, "call");
    }
}

#[test]
fn export_bindings_core() {
    let mut write = Write::default();
    actions(&mut write);
    let imports: String = write
        .imports
        .iter()
        .map(|name| format!("import type {{ {name} }} from './{name}.ts';\n"))
        .collect();
    let text = format!(
        "// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.\n\
         import {{ call, save, type CallOptions }} from '../call.ts';\n{imports}\n\
         export const core = {{\n{}\n}};\n",
        write.lines.join(",\n")
    );
    let config = Config::from_env();
    std::fs::create_dir_all(config.out_dir()).unwrap();
    std::fs::write(config.out_dir().join("core.ts"), text).unwrap();
}
