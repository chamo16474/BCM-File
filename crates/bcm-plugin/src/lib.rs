// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Runs plugins that suggest new names for files, or report about them. A plugin is a
//! WebAssembly file. It gets a text and returns a text, and that is all it can do: it is given
//! no function of this computer, so it cannot reach files, the network, the clock or other
//! programs. Its time and memory are limited. `docs/plugins/README.md` describes the format.

use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, TrapCode};

const MOST_MEMORY: usize = 64 << 20;
/// Steps of the interpreter. Used up after a second or two.
const MOST_WORK: u64 = 1_000_000_000;
pub const LARGEST_FILE: u64 = 8 << 20;
/// All contents for one report together.
pub const MOST_CONTENT: u64 = 16 << 20;
const LONGEST_REPORT: usize = 4 << 20;

/// What a plugin offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Abilities {
    pub renames: bool,
    pub reports: bool,
    /// Its reports are about the contents, too.
    pub reads_content: bool,
}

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
    #[error("its answer cannot be used")]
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

fn load(plugin: &[u8]) -> Result<(Engine, Module), Error> {
    let bad = |error: wasmi::Error| Error::NotAPlugin(error.to_string());
    let engine = Engine::new(Config::default().consume_fuel(true));
    let module = Module::new(&engine, plugin).map_err(bad)?;
    match module.imports().next() {
        Some(_) => Err(Error::WantsMore),
        None => Ok((engine, module)),
    }
}

/// Runs nothing of it.
pub fn abilities(plugin: &[u8]) -> Result<Abilities, Error> {
    let (_, module) = load(plugin)?;
    let has = |name: &str| module.exports().any(|export| export.name() == name);
    Ok(Abilities {
        renames: has("rename"),
        reports: has("report"),
        reads_content: has("reads_content"),
    })
}

/// Calls `function` with the input, and returns its text.
fn run(plugin: &[u8], function: &str, input: &[u8]) -> Result<String, Error> {
    let (engine, module) = load(plugin)?;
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
    let work = instance
        .get_typed_func::<(u32, u32), u64>(&store, function)
        .map_err(|_| missing(function))?;

    let length = u32::try_from(input.len()).map_err(|_| Error::TooLong)?;
    let place = allocate.call(&mut store, length).map_err(failed)?;
    memory
        .write(&mut store, place as usize, input)
        .map_err(|_| Error::Failed("it has no room for the input".to_owned()))?;
    let answer = work.call(&mut store, (place, length)).map_err(failed)?;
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
    Ok(output.to_owned())
}

/// The names that the plugin suggests, in the order of the items.
pub fn suggest(plugin: &[u8], items: &[Item]) -> Result<Vec<String>, Error> {
    let output = run(plugin, "rename", lines(items).as_bytes())?;
    let names: Vec<String> = output.lines().map(str::to_owned).collect();
    match names.len() == items.len() {
        true => Ok(names),
        false => Err(Error::WrongAnswer),
    }
}

/// What the plugin says about the items. `contents` has one part for each item, which is empty
/// for folders, and for everything if the plugin does not read contents.
pub fn report(plugin: &[u8], items: &[Item], contents: &[Vec<u8>]) -> Result<String, Error> {
    let sizes = contents.iter().map(Vec::len).chain(std::iter::repeat(0));
    let mut input = String::new();
    for (line, size) in lines(items).lines().zip(sizes) {
        input += &format!("{line}\t{size}\n");
    }
    input.push('\n');
    let mut input = input.into_bytes();
    input.extend(contents.iter().flatten());
    let text = run(plugin, "report", &input)?;
    let text = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
    let text: String = text.collect();
    match text.len() > LONGEST_REPORT || text.trim().is_empty() {
        true => Err(Error::WrongAnswer),
        false => Ok(text),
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
    fn a_plugin_reports_about_contents() {
        let binary = wat::parse_str(include_str!("../../../docs/plugins/count.wat")).unwrap();
        assert_eq!(binary, include_bytes!("../../../docs/plugins/count.wasm"));
        let can = abilities(&binary).unwrap();
        assert!(can.reports && can.reads_content && !can.renames);
        let given = items(&["a.txt", "b.txt", "c"]);
        let contents = [b"1\n2\n\n3\n".to_vec(), "සි\n".into(), Vec::new()];
        let text = report(&binary, &given, &contents).unwrap();
        assert_eq!(text, "5 lines in the selected files\n");
        let large = vec![b'\n'; 1_234_567];
        let text = report(&binary, &items(&["x"]), &[large]).unwrap();
        assert_eq!(text, "1234567 lines in the selected files\n");
        assert!(report(&binary, &[], &[]).unwrap().starts_with("0 lines"));
        let other = wat::parse_str(SAMPLE).unwrap();
        let can = abilities(&other).unwrap();
        assert!(can.renames && !can.reports && !can.reads_content);
        assert!(report(&other, &given, &[]).is_err());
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
