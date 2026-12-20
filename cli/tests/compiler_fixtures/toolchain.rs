use super::*;

pub struct Compiler(Vec<String>);

impl Compiler {
    pub fn select(cpp: bool, runtime: bool) -> Option<Self> {
        let (key, mut candidates, standard) = if cpp {
            ("CXX", vec!["c++", "clang++", "g++"], "-std=c++23")
        } else {
            ("CC", vec!["cc", "clang", "gcc"], "-std=c17")
        };
        let custom = env::var(key).ok().filter(|s| !s.is_empty());
        if let Some(value) = &custom {
            candidates = vec![value];
        } else if runtime {
            candidates.swap(0, 1);
        }
        let work = Work::new();
        let probe = if cpp {
            work.file(
                "probe.cpp",
                "#include <expected>\nstd::expected<int,int> result{1};\n",
            )
        } else {
            work.file("probe.c", "#include <stdbool.h>\nbool ok = true;\n")
        };
        for candidate in candidates {
            let mut args = words(candidate);
            if args.is_empty() {
                continue;
            }
            args.extend([standard, "-Wall", "-Wextra", "-Werror"].map(String::from));
            if runtime && cpp {
                args.extend(["-fno-exceptions", "-fno-rtti"].map(String::from));
            } else if runtime {
                args.push("-pedantic".into());
            }
            let compiler = Self(args);
            let mut cmd = compiler.command(&work, &[]);
            cmd.arg("-fsyntax-only").arg(&probe);
            if run_command_bounded(&mut cmd, Duration::from_secs(30), 65536)
                .is_ok_and(|result| result.status.success() && !result.timed_out)
            {
                return Some(compiler);
            }
        }
        assert!(
            custom.is_none() && env::var_os("CI").is_none(),
            "no {key} supporting {standard}"
        );
        eprintln!("Set {key} to a compiler supporting {standard}");
        None
    }
    fn command(&self, work: &Work, includes: &[&Path]) -> Command {
        let mut cmd = Command::new(&self.0[0]);
        cmd.current_dir(&work.0).args(&self.0[1..]);
        for include in includes {
            cmd.arg("-I").arg(include);
        }
        cmd
    }
    pub fn build(&self, work: &Work, includes: &[&Path], args: &[&str]) {
        run(self.command(work, includes).args(args), 60, 0);
    }
}

// CC/CXX may include wrapper commands and quoted paths. Honor quoting and
// escapes without starting a shell or expanding environment references.
fn words(value: &str) -> Vec<String> {
    if Path::new(value).is_file() {
        return vec![value.into()];
    }
    let mut args = Vec::new();
    let mut token = String::new();
    let mut chars = value.chars();
    let mut quote = None;
    let mut started = false;
    while let Some(c) = chars.next() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c == '\\' && quote != Some('\'') {
            let next = chars.next().expect("trailing escape in CC/CXX");
            if quote.is_some() && !matches!(next, '\\' | '"') {
                token.push('\\');
            }
            token.push(next);
        } else if quote.is_none() && c.is_ascii_whitespace() {
            if started {
                args.push(std::mem::take(&mut token));
                started = false;
            }
            continue;
        } else {
            token.push(c);
        }
        started = true;
    }
    assert!(quote.is_none(), "unclosed quote in CC/CXX");
    if started {
        args.push(token);
    }
    args
}

#[test]
fn quoted_compiler_wrappers() {
    assert_eq!(
        words(r#"ccache "/a path/cc" -DNAME='hello world' -I/usr/lib\ test"#),
        [
            "ccache",
            "/a path/cc",
            "-DNAME=hello world",
            "-I/usr/lib test"
        ]
    );
}
