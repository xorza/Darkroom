use super::*;

#[test]
fn cache_root_is_named_after_stem_beside_the_file() {
    // Absolute path: cache sits in the same dir, stem + `.darkroom-cache`.
    assert_eq!(
        root(Path::new("/proj/scene.darkroom")),
        PathBuf::from("/proj/scene.darkroom-cache")
    );
    // Relative path keeps its (empty) parent.
    assert_eq!(
        root(Path::new("scene.darkroom")),
        PathBuf::from("scene.darkroom-cache")
    );
    // The extension names the store in its lower case, so a zipped project beside a plain one
    // of the same stem keeps a store of its own.
    assert_eq!(
        root(Path::new("/proj/scene.darkroomz")),
        PathBuf::from("/proj/scene.darkroomz-cache")
    );
    assert_eq!(
        root(Path::new("/proj/scene.DARKROOM")),
        PathBuf::from("/proj/scene.darkroom-cache")
    );
    // Two projects in one dir get distinct stores.
    assert_ne!(
        root(Path::new("/proj/a.darkroom")),
        root(Path::new("/proj/b.darkroom"))
    );
}
