//! [`ModuleOrder`]: the order the modules of a crate, or of one of its folders, import each other in,
//! for the crate's own test to hold.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::fs;

/// The order the modules of one folder keep, held against every `crate::` path of their shipped
/// code that names one.
#[derive(Debug, Clone, Copy)]
pub struct ModuleOrder {
    /// The module whose children the order holds, as `core` for those of `crate::core` and
    /// `core::edit` for those of `crate::core::edit`; empty for the crate's top-level modules.
    pub within: &'static str,
    /// Each tier imports only the tiers before it, and no other module of its own.
    pub tiers: &'static [&'static [&'static str]],
    /// Modules that do not ship and may import any other.
    pub outside: &'static [&'static str],
    /// The edges kept against the order: importer, imported.
    pub kept: &'static [(&'static str, &'static str)],
}

impl ModuleOrder {
    /// Hold the order against the crate whose sources are under `src`; a fault names a file from
    /// the folder of [`Self::within`].
    ///
    /// # Panics
    /// Naming every fault at once: a file and the import it holds against the order, a grouped
    /// path, as `crate::{…}`, which hides the modules it names, a module with no place, a listed
    /// module with no file or two places, a kept edge no file holds against the order.
    pub fn assert_held(&self, src: &Path) {
        let faults = self.faults(src);
        assert!(
            faults.is_empty(),
            "the module order is broken:\n{}",
            faults.join("\n")
        );
    }

    fn faults(&self, src: &Path) -> Vec<String> {
        let mut faults = BTreeSet::new();
        let mut found = BTreeSet::new();
        let mut kept = BTreeSet::new();
        let (root, prefix) = if self.within.is_empty() {
            (src.to_path_buf(), "crate::".to_owned())
        } else {
            (
                src.join(self.within.replace("::", "/")),
                format!("crate::{}::", self.within),
            )
        };
        for path in rust_files(&root) {
            let parts: Vec<&str> = path
                .strip_prefix(&root)
                .unwrap()
                .iter()
                .map(|part| part.to_str().unwrap())
                .collect();
            let module = parts[0].trim_end_matches(".rs");
            if module == "lib" || module == "mod" {
                continue;
            }
            found.insert(module.to_owned());
            if self.outside.contains(&module) {
                continue;
            }
            let Some(from) = self.tier(module) else {
                faults.insert(format!("{module} has no place in the order"));
                continue;
            };
            if !ships(&parts) {
                continue;
            }
            let file = parts.join("/");
            for target in named_modules(&fs::read_to_string(&path).unwrap(), &prefix) {
                if target == "{" {
                    faults.insert(format!("{file} groups its `{prefix}` imports"));
                } else if target != module && self.tier(target).is_some_and(|to| to >= from) {
                    if let Some(&edge) = self.kept.iter().find(|&&edge| edge == (module, target)) {
                        kept.insert(edge);
                    } else {
                        faults.insert(format!("{file} imports {target}"));
                    }
                }
            }
        }
        let mut listed = BTreeSet::new();
        for module in self.tiers.iter().copied().flatten().chain(self.outside) {
            if !listed.insert(*module) {
                faults.insert(format!("{module} is listed twice"));
            }
            if !found.contains(*module) {
                faults.insert(format!("{module} is listed and has no file"));
            }
        }
        for edge in self.kept {
            if !kept.contains(edge) {
                let (importer, imported) = edge;
                faults.insert(format!(
                    "{importer} → {imported} is kept and no file holds it against the order"
                ));
            }
        }
        faults.into_iter().collect()
    }

    fn tier(&self, module: &str) -> Option<usize> {
        self.tiers.iter().position(|tier| tier.contains(&module))
    }
}

/// Every `.rs` file under `root`.
fn rust_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.push(path);
            }
        }
    }
    files
}

/// A bench, a test or a test's helpers may import any module wherever its file lies, as a file of
/// its own or a folder of them.
fn ships(parts: &[&str]) -> bool {
    !parts
        .iter()
        .any(|part| ["tests", "test_internals", "bench"].contains(&part.trim_end_matches(".rs")))
}

/// The name after each `prefix` in the shipped code of `text`, a module's or an item's, and `{` for a
/// grouped path.
fn named_modules<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    let mut named = Vec::new();
    for line in shipped(text) {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for (at, _) in line.match_indices(prefix) {
            if line[..at].ends_with(is_name) {
                continue;
            }
            let path = &line[at + prefix.len()..];
            named.push(if path.starts_with('{') {
                "{"
            } else {
                path.split(|c| !is_name(c)).next().unwrap()
            });
        }
    }
    named
}

/// The lines of `text` outside its gated inline modules, `#[cfg(test)] mod tests { … }` and the
/// like, each closed by the first `}` at the line's start, as rustfmt writes it. By lines, so CRLF
/// line endings, as a Windows checkout may have, read as any other.
fn shipped(text: &str) -> Vec<&str> {
    let mut shipped = Vec::new();
    // Whether the attributes above the line gate the item they lead to.
    let mut gated = false;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("#[") {
            gated |= gates(line);
        } else if gated && opens_module(line) {
            lines.by_ref().find(|line| *line == "}");
            gated = false;
            continue;
        } else if !line.starts_with([' ', ')']) {
            gated = false;
        }
        shipped.push(line);
    }
    shipped
}

/// Whether `attribute` leaves its item out of the shipped build.
fn gates(attribute: &str) -> bool {
    [
        "#[cfg(test)]",
        "#[cfg(all(test,",
        "#[cfg(feature = \"internals\")]",
    ]
    .iter()
    .any(|gate| attribute.starts_with(gate))
}

/// Whether `line` opens an inline module: `mod a {` under any visibility, and not `mod a;`.
fn opens_module(line: &str) -> bool {
    line.ends_with('{') && line.split(' ').any(|word| word == "mod")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TempDir;

    const ORDER: ModuleOrder = ModuleOrder {
        within: "",
        tiers: &[&["base"], &["left", "right"], &["top"]],
        outside: &["internals"],
        kept: &[("base", "top")],
    };

    /// A source tree that holds [`ORDER`], with `changed` files written over it.
    fn tree(changed: &[(&str, &str)]) -> TempDir {
        let dir = TempDir::new("module-order");
        let held = [
            ("lib.rs", "mod base;\npub use crate::top::Top;\n"),
            ("base.rs", "use crate::top::Top;\n"),
            ("left/mod.rs", "use crate::base::Base;\n"),
            ("right.rs", ""),
            ("top/mod.rs", "use crate::left::Left;\n"),
            ("internals/mod.rs", "use crate::top::Top;\n"),
        ];
        for (name, text) in held.iter().chain(changed) {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
        }
        dir
    }

    /// Each fault is named with its file: an import of a later tier, one inside a tier, one in a
    /// file deep in its module or after a gated module, a grouped import and a module with no
    /// place, all in one report.
    #[test]
    fn each_fault_is_named() {
        for (name, text, fault) in [
            ("left/mod.rs", "use crate::top::Top;\n", "imports top"),
            ("left/mod.rs", "use crate::right::Right;\n", "imports right"),
            (
                "left/deep/inner.rs",
                "fn f() { crate::top::f(); }\n",
                "imports top",
            ),
            (
                "left/mod.rs",
                "#[cfg(test)]\nmod tests;\nuse crate::top::Top;\n",
                "imports top",
            ),
            (
                "left/mod.rs",
                "#[cfg(test)]\nmod tests {\n    use crate::top::A;\n}\nuse crate::right::B;\n",
                "imports right",
            ),
            (
                "left/mod.rs",
                "#[cfg(debug_assertions)]\nmod checks {\n    use crate::top::A;\n}\n",
                "imports top",
            ),
            (
                "left/mod.rs",
                "use crate::{base::Base, top::Top};\n",
                "groups its `crate::` imports",
            ),
        ] {
            assert_eq!(
                ORDER.faults(tree(&[(name, text)]).path()),
                [format!("{name} {fault}")],
                "{text}"
            );
        }
        assert_eq!(
            ORDER.faults(
                tree(&[
                    ("stray.rs", "use crate::top::Top;\n"),
                    ("right.rs", "use crate::left::Left;\nuse crate::top::Top;\n"),
                ])
                .path()
            ),
            [
                "right.rs imports left",
                "right.rs imports top",
                "stray has no place in the order"
            ]
        );
    }

    /// The order of one folder's modules names their files from it, and reads the paths into that
    /// folder alone: one to another top-level module or to an item of the folder's own file is not
    /// its to judge. The folder's own file, as the crate's, may import any.
    #[test]
    fn a_folder_keeps_an_order_of_its_own() {
        let order = ModuleOrder {
            within: "left",
            tiers: &[&["a"], &["b"]],
            outside: &[],
            kept: &[],
        };
        let held = [
            ("left/mod.rs", "use crate::left::b::B;\n"),
            (
                "left/a.rs",
                "use crate::top::Top;\nuse crate::left::Left;\nuse crate::top::left::b::B;\n",
            ),
            ("left/b/mod.rs", "use crate::left::a::A;\n"),
        ];
        order.assert_held(tree(&held).path());
        let broken = [
            held[0],
            (
                "left/a.rs",
                "use crate::left::b::B;\nuse crate::left::{b::C};\n",
            ),
            held[2],
        ];
        assert_eq!(
            order.faults(tree(&broken).path()),
            ["a.rs groups its `crate::left::` imports", "a.rs imports b"]
        );

        let deep = ModuleOrder {
            within: "left::deep",
            ..order
        };
        let files = [
            ("left/deep/a.rs", "use crate::left::deep::b::B;\n"),
            ("left/deep/b.rs", "use crate::left::deep::a::A;\n"),
        ];
        assert_eq!(deep.faults(tree(&files).path()), ["a.rs imports b"]);
    }

    /// An order that lists what the sources do not hold is stale: a module with no file, in a tier
    /// or outside, and a kept edge, gone from the sources or no longer against the order. So is a
    /// module listed twice, whose second place would go unread. An empty folder faults on each, so a scan that reads nothing
    /// passes nothing.
    #[test]
    fn a_stale_order_is_named() {
        assert_eq!(
            ORDER.faults(tree(&[("base.rs", "")]).path()),
            ["base → top is kept and no file holds it against the order"]
        );
        let reordered = ModuleOrder {
            tiers: &[&["left"], &["top"], &["base", "right"]],
            outside: &["internals", "right"],
            ..ORDER
        };
        assert_eq!(
            reordered.faults(tree(&[]).path()),
            [
                "base → top is kept and no file holds it against the order",
                "left/mod.rs imports base",
                "right is listed twice",
            ]
        );
        assert_eq!(
            ORDER.faults(TempDir::new("module-order-empty").path()),
            [
                "base is listed and has no file",
                "base → top is kept and no file holds it against the order",
                "internals is listed and has no file",
                "left is listed and has no file",
                "right is listed and has no file",
                "top is listed and has no file",
            ]
        );
    }

    /// What may name any module, or names none: an import of an earlier tier, of the module itself
    /// and of a crate-root item, a comment, another crate's path, each gated inline module, also
    /// under CRLF and a second attribute, and a test or a bench as a file and as a folder.
    #[test]
    fn what_keeps_the_order_passes() {
        let any = "use crate::top::Top;\n";
        ORDER.assert_held(
            tree(&[
                (
                    "left/mod.rs",
                    "//! [`crate::top`]\nuse crate::base::Base;\nuse crate::left::a::A;\n\
                 use crate::Root;\nuse other_crate::top::Top;\n// crate::top\n",
                ),
                (
                    "right.rs",
                    "#[cfg(feature = \"internals\")]\npub(crate) mod internals {\n    \
                 use crate::top::A;\n}\n\n#[cfg(all(test, feature = \"x\"))]\n\
                 #[expect(\n    dead_code,\n    reason = \"r\"\n)]\nmod checks {\n    \
                 use crate::top::B;\n}\n",
                ),
                (
                    "left/crlf.rs",
                    "#[cfg(test)]\r\nmod tests {\r\n    use crate::top::C;\r\n}\r\n",
                ),
                ("left/tests.rs", any),
                ("left/tests/deep.rs", any),
                ("left/bench.rs", any),
                ("left/bench/deep.rs", any),
                ("left/test_internals.rs", any),
            ])
            .path(),
        );
    }

    #[test]
    #[should_panic(expected = "the module order is broken:\nright.rs imports top")]
    fn a_broken_order_panics_with_its_faults() {
        ORDER.assert_held(tree(&[("right.rs", "use crate::top::Top;\n")]).path());
    }
}
