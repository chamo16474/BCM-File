// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Runs plugins that suggest new names for files. A plugin is a WebAssembly file. It gets a
//! list of names and returns a list of names, and that is all it can do: it is given no
//! function of this computer, so it cannot reach files, the network, the clock or other
//! programs. Its time and memory are limited. `docs/plugins/README.md` describes the format.

use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, TrapCode};

const MOST_MEMORY: usize = 64 << 20;
/// Steps of the interpreter. Used up after a second or two.
const MOST_WORK: u64 = 1_000_000_000;
pub const LARGEST_FILE: u64 = 8 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub is_folder: bool,
    pub size: u64,
    /// Such as `2026-12-25 07:30`, in local time.
    pub modified: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("this is not a plugin: {0}")]
    NotAPlugin(String),
    #[error("it wants to use something outside, which plugins never can")]
    WantsMore,
    #[error("it took too long")]
    TooLong,
    #[error("it failed: {0}")]
    Failed(String),
    #[error("it did not return one name for each item")]
    WrongAnswer,
    /// The words of the plugin.
    #[error("{0}")]
    Says(String),
}

fn failed(error: impl Into<wasmi::Error>) -> Error {
    let error = error.into();
    match error.as_trap_code() {
        Some(TrapCode::OutOfFuel) => Error::TooLong,
        _ => Error::Failed(error.to_string()),
    }
}

/// The names that the plugin suggests, in the order of the items.
pub fn suggest(plugin: &[u8], items: &[Item]) -> Result<Vec<String>, Error> {
    let bad = |error: wasmi::Error| Error::NotAPlugin(error.to_string());
    let engine = Engine::new(Config::default().consume_fuel(true));
    let module = Module::new(&engine, plugin).map_err(bad)?;
    if module.imports().next().is_some() {
        return Err(Error::WantsMore);
    }
    let limits = StoreLimitsBuilder::new()
        .memory_size(MOST_MEMORY)
        .table_elements(100_000)
        .instances(1)
        .memories(1)
        .tables(4)
        .build();
    let mut store = Store::new(&engine, limits);
    store.limiter(|limits: &mut StoreLimits| limits);
    store.set_fuel(MOST_WORK).map_err(failed)?;
    let linker = <Linker<StoreLimits>>::new(&engine);
    let instance = linker
        .instantiate_and_start(&mut store, &module)
        .map_err(failed)?;
    let missing = |what: &str| Error::NotAPlugin(format!("\"{what}\" is missing"));
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or_else(|| missing("memory"))?;
    let allocate = instance
        .get_typed_func::<u32, u32>(&store, "allocate")
        .map_err(|_| missing("allocate"))?;
    let rename = instance
        .get_typed_func::<(u32, u32), u64>(&store, "rename")
        .map_err(|_| missing("rename"))?;

    let input = lines(items);
    let length = u32::try_from(input.len()).map_err(|_| Error::TooLong)?;
    let place = allocate.call(&mut store, length).map_err(failed)?;
    memory
        .write(&mut store, place as usize, input.as_bytes())
        .map_err(|_| Error::Failed("it has no room for the names".to_owned()))?;
    let answer = rename.call(&mut store, (place, length)).map_err(failed)?;
    let (start, length) = ((answer >> 32) as usize, answer as u32 as usize);
    let output = start
        .checked_add(length)
        .and_then(|end| memory.data(&store).get(start..end))
        .ok_or(Error::WrongAnswer)?;
    let output = std::str::from_utf8(output).map_err(|_| Error::WrongAnswer)?;
    if let Some(words) = output.strip_prefix('\t') {
        let words = words.chars().filter(|c| !c.is_control()).take(200);
        return Err(Error::Says(words.collect()));
    }
    let names: Vec<String> = output.lines().map(str::to_owned).collect();
    match names.len() == items.len() {
        true => Ok(names),
        false => Err(Error::WrongAnswer),
    }
}

/// One line for each item. A name in Windows can contain neither a tab nor a new line.
fn lines(items: &[Item]) -> String {
    let mut text = String::new();
    for item in items {
        let kind = if item.is_folder { "folder" } else { "file" };
        let (name, size, modified) = (&item.name, item.size, &item.modified);
        text += &format!("{name}\t{kind}\t{size}\t{modified}\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../docs/plugins/spaces.wat");

    fn items(names: &[&str]) -> Vec<Item> {
        let item = |name: &&str| Item {
            name: (*name).to_owned(),
            is_folder: false,
            size: 5,
            modified: "2026-12-25 07:30".to_owned(),
        };
        names.iter().map(item).collect()
    }

    /// A plugin with this body of "rename".
    fn plugin(body: &str) -> Vec<u8> {
        let text = format!(
            r#"(module (memory (export "memory") 1)
            (func (export "allocate") (param i32) (result i32) i32.const 1024)
            (data (i32.const 0) "\tnot today\0a")
            (func (export "rename") (param i32 i32) (result i64) {body}))"#
        );
        wat::parse_str(text).unwrap()
    }

    #[test]
    fn the_sample_plugin_works_and_is_up_to_date() {
        let binary = wat::parse_str(SAMPLE).unwrap();
        let shipped = include_bytes!("../../../docs/plugins/spaces.wasm");
        assert_eq!(binary, shipped);
        let given = items(&["my_photo_1.jpg", "සිංහල_1.txt", "plain"]);
        let names = suggest(&binary, &given).unwrap();
        assert_eq!(names, ["my photo 1.jpg", "සිංහල 1.txt", "plain"]);
        // Needs more memory than it has at first.
        let many = vec!["a_long_name_that_is_repeated"; 20_000];
        let names = suggest(&binary, &items(&many)).unwrap();
        assert!(names.len() == many.len() && names[19_999] == "a long name that is repeated");
    }

    #[test]
    fn a_plugin_cannot_take_all_time_or_memory() {
        let endless = plugin("(loop br 0) i64.const 0");
        assert_eq!(suggest(&endless, &items(&["a"])), Err(Error::TooLong));
        // Asks for 4 GB, gets -1, and returns a place outside of its memory.
        let greedy = plugin(
            "(i64.extend_i32_u (memory.grow (i32.const 65000))) i64.const 32 i64.shl i64.const 9 i64.or",
        );
        assert_eq!(suggest(&greedy, &items(&["a"])), Err(Error::WrongAnswer));
        let deep = plugin("(call 1 (i32.const 0) (i32.const 0))");
        assert!(matches!(
            suggest(&deep, &items(&["a"])),
            Err(Error::Failed(_))
        ));
    }

    #[test]
    fn a_plugin_cannot_reach_outside() {
        let wants = r#"(module (import "wasi_snapshot_preview1" "fd_write"
            (func (param i32 i32 i32 i32) (result i32))))"#;
        let wants = wat::parse_str(wants).unwrap();
        assert_eq!(suggest(&wants, &[]), Err(Error::WantsMore));
    }

    #[test]
    fn wrong_answers_are_refused() {
        let says = plugin("i64.const 11");
        let answer = suggest(&says, &items(&["a"]));
        assert_eq!(answer, Err(Error::Says("not today".to_owned())));
        let nothing = plugin("i64.const 0");
        assert_eq!(suggest(&nothing, &items(&["a"])), Err(Error::WrongAnswer));
        assert!(matches!(suggest(b"MZ", &[]), Err(Error::NotAPlugin(_))));
        let empty = wat::parse_str("(module)").unwrap();
        assert!(matches!(suggest(&empty, &[]), Err(Error::NotAPlugin(_))));
    }
}
