//! Arbitrary `replace --script` scripts, `fields` programs and input text
//! through the parsers and engines: they must never panic.
#![no_main]

use libfuzzer_sys::fuzz_target;
use vaqum::text::awk::{Filter, OutFormat, Program, RunOpts, Runner, Splitter};
use vaqum::text::sed::Script;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let mut parts = text.splitn(3, '\n');
    let script = parts.next().unwrap_or_default();
    let program = parts.next().unwrap_or_default();
    let input = parts.next().unwrap_or_default();

    if let Ok(s) = Script::parse(&[script.to_string()]) {
        let _ = s.run(input, false);
        let _ = s.run(input, true);
    }

    let prog = match Program::columns_shorthand(program) {
        Some(cols) => Program::columns(cols),
        None => match Program::parse(program) {
            Ok(p) => p,
            Err(_) => return,
        },
    };
    for (csv, header, to) in [
        (false, false, None),
        (true, true, Some(OutFormat::Table)),
        (false, true, Some(OutFormat::Json)),
    ] {
        let opts = RunOpts {
            splitter: Splitter::new(None, csv).unwrap(),
            header,
            ofs: " ".into(),
            to,
            filter: Filter::parse(script).ok(),
        };
        if let Ok(mut r) = Runner::new(&prog, opts, Box::new(std::io::sink())) {
            let _ = r.start_input("fuzz");
            for line in input.lines() {
                if r.line(line).is_err() {
                    break;
                }
            }
            let _ = r.finish();
        }
    }
});
