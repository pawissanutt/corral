use super::*;

#[derive(Debug, Clone, PartialEq)]
struct Value(u8);

impl Tracked for Value {
    const MAP: Map = Map::Items;
}

fn map() -> Entries<String, Value> {
    let mut map = Entries::default();
    map.insert("a".into(), Value(1));
    map.insert("b".into(), Value(2));
    map
}

#[test]
fn a_write_takes_a_fresh_revision_for_its_key_only_and_a_clone_keeps_them() {
    let mut map = map();
    let (a, b) = (map.revision_of("a"), map.revision_of("b"));
    assert_eq!(map.revision_of("absent"), 0);
    let copy = map.clone();
    if let Some(value) = map.get_mut("b") {
        value.0 = 3;
    }
    assert_eq!(
        map.revision_of("a"),
        a,
        "another key's write keeps this one"
    );
    assert_ne!(map.revision_of("b"), b);
    assert_eq!(copy.revision_of("b"), b);
    let _ = map.get_mut("absent");
    assert_eq!(map.revision_of("absent"), 0);
    map.values_mut().for_each(|_| ());
    assert_ne!(map.revision_of("a"), a, "a bulk write changes every key");
    map.remove("a");
    assert_eq!(map.revision_of("a"), 0);
    map.insert("a".into(), Value(1));
    assert_ne!(map.revision_of("a"), 0);
}

#[test]
fn a_recording_lists_the_entries_read_and_nests() {
    let map = map();
    let ((), outer) = watch(|| {
        let _ = map.get("a");
        let _ = map.get("a");
        let ((), inner) = watch(|| {
            let _ = map.contains_key("missing");
        });
        assert_eq!(inner.len(), 1);
    });
    let keys: Vec<_> = outer.iter().map(|read| read.key.as_deref()).collect();
    assert_eq!(keys, [Some("a"), Some("missing")]);
    assert_eq!(watch(|| map.len()).1[0].key, None, "a whole-map read");
    let _ = map.get("unrecorded");
    assert!(watch(|| ()).1.is_empty());
    let ((), reads) = watch(|| {
        unrecorded(|| map.len());
        let _ = map.get("b");
    });
    assert_eq!(
        reads.len(),
        1,
        "an unrecorded read is left out, later ones are kept"
    );
}
