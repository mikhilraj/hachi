# Structure maps

Generated documentation: one file tree and one count table per active config target, plus the
planned repository layout, the sample generated project and the Python worker's layout. The
generator reads the current tree on disk and the active rows of
`_cross_target/folder-structures/repo.toml [targets]`; it does not read `config/project.toml`
and writes no app display name. These pages are documentation, not generation inputs.

From the Hachi repository root, regenerate the Markdown maps, HTML index and explorer together.
Use `--check` to report stale or missing pages without writing them.

```sh
cargo run --manifest-path cli/Cargo.toml -p hachi-devtools -- structures --stack-root .
cargo run --manifest-path cli/Cargo.toml -p hachi-devtools -- structures --check --stack-root .
```

To browse the explorer with live file contents, run the following command and open
<http://127.0.0.1:8765/_blueprints/structures/explorer.html>.

```sh
cargo run --manifest-path cli/Cargo.toml -p hachi-devtools -- serve --stack-root .
```

| Target | Total | folder-structures | design-rules | code-structures | comment-structures | compliance |
|---|---:|---:|---:|---:|---:|---:|
