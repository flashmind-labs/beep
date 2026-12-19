use std::path::{Path, PathBuf};

use boa_engine::{
    Context, JsNativeError, JsResult, JsString, Module, Source,
    module::{ModuleLoader, Referrer},
};
use std::{cell::RefCell, collections::HashMap};

/// Source files one plugin may load, the entry included.
const MAX_FILES: usize = 32;
/// Source bytes one plugin may load, over all its files.
const MAX_SOURCE_BYTES: usize = 512 * 1024;

/// Turns an import into a JavaScript path inside the plugin folder, never
/// above it. `base` is the importing file's name.
fn resolve(base: &str, name: &str) -> JsResult<String> {
    let refuse =
        |why: &str| boa_engine::JsError::from(JsNativeError::typ().with_message(why.to_owned()));
    let relative = name.starts_with("./") || name.starts_with("../");
    if !relative || name.contains('\\') {
        return Err(refuse(
            "only relative imports such as \"./draw.js\" are allowed",
        ));
    }

    let mut parts: Vec<&str> = base
        .rsplit_once('/')
        .map_or("", |(folder, _)| folder)
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.pop().is_none() => {
                return Err(refuse("the import leaves the plugin folder"));
            }
            ".." => {}
            other => parts.push(other),
        }
    }

    let resolved = parts.join("/");
    match Path::new(&resolved)
        .extension()
        .and_then(|ext| ext.to_str())
    {
        Some("js") => Ok(resolved),
        Some("ts" | "tsx") => Err(refuse(
            "build TypeScript to JavaScript before importing it; only .js files can be imported",
        )),
        _ => Err(refuse("only .js files can be imported")),
    }
}

/// Reads compiled JavaScript modules and counts them against the plugin's limits.
pub(crate) struct Sources {
    root: PathBuf,
    files: usize,
    bytes: usize,
}

impl Sources {
    /// `root` is the plugin folder, canonical.
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            files: 0,
            bytes: 0,
        }
    }

    fn read(&mut self, name: &str) -> Result<String, String> {
        if Path::new(name).extension().and_then(|ext| ext.to_str()) != Some("js") {
            return Err("build plugin sources to JavaScript before loading them; only .js files can be loaded".to_owned());
        }

        let path = self.root.join(name);
        let real = path
            .canonicalize()
            .map_err(|error| format!("cannot read {name}: {error}"))?;
        if !real.starts_with(&self.root) {
            return Err(format!("{name} is outside the plugin folder"));
        }

        let text = std::fs::read_to_string(&real)
            .map_err(|error| format!("cannot read {name}: {error}"))?;
        self.files += 1;
        self.bytes = self.bytes.saturating_add(text.len());
        if self.files > MAX_FILES || self.bytes > MAX_SOURCE_BYTES {
            return Err(format!(
                "the plugin loads more than {MAX_FILES} files or {} KB of source",
                MAX_SOURCE_BYTES / 1024
            ));
        }

        Ok(text)
    }
}

pub(crate) struct Imports {
    sources: RefCell<Sources>,
    modules: RefCell<HashMap<String, Module>>,
}

impl Imports {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            sources: RefCell::new(Sources::new(root)),
            modules: RefCell::default(),
        }
    }
    pub(crate) fn load(&self, base: &str, name: &str, ctx: &mut Context) -> JsResult<Module> {
        let path = resolve(base, name)?;
        if let Some(module) = self.modules.borrow().get(&path) {
            return Ok(module.clone());
        }
        let script = self
            .sources
            .borrow_mut()
            .read(&path)
            .map_err(|why| JsNativeError::typ().with_message(why))?;
        let module = Module::parse(
            Source::from_bytes(&script).with_path(Path::new(&path)),
            None,
            ctx,
        )?;
        self.modules.borrow_mut().insert(path, module.clone());
        Ok(module)
    }
}
impl ModuleLoader for Imports {
    fn load_imported_module(
        &self,
        referrer: Referrer,
        specifier: JsString,
        finish_load: Box<dyn FnOnce(JsResult<Module>, &mut Context)>,
        ctx: &mut Context,
    ) {
        let base = referrer.path().and_then(Path::to_str).unwrap_or_default();
        finish_load(
            self.load(base, &specifier.to_std_string_escaped(), ctx),
            ctx,
        );
    }
}

#[cfg(test)]
#[path = "tests/source.rs"]
mod tests;
