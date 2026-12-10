//! End-to-end tests. Each one runs the real binary on a fixture built under the
//! temp dir with made-up notes only.

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: &str = r#"# Test schema

```yaml
root: .
synonyms:
  created_date: created
  captured: created
scopes:
  Kitchen:
    domain: [kitchen]
    types:
      recipe:
        created: {required: true, kind: date}
        status: {required: true, values: [made, want, tweaking]}
        servings: {kind: number}
      reference: {}
  School:
    domain: [course-a, course-b]
    types:
      lecture:
        created: {required: true, kind: date}
      homework:
        due: {required: true, kind: date}
        status: {values: [todo, done]}
        parts: {kind: list}
```
"#;

const GOOD_RECIPE: &str = "---\ntags: [kitchen, recipe, noodles]\ncreated: 2026-10-01\nstatus: made\n---\n# Garlic Noodles\n";

const POISON: &str = "---\ntitle: \"a \"b\" c\"\n---\n";

const INVARIANT_SCHEMA: &str = r#"# Invariant schema

```yaml
root: .
exclude: [Private]
skip_names: [Templates, node_modules]
scopes:
  Kitchen:
    domain: [kitchen]
    types:
      reference: {}
```
"#;

const EXCLUDE_SCHEMA: &str = r#"# Exclude schema

```yaml
root: .
exclude: [Private]
scopes:
  Kitchen:
    domain: [kitchen]
    types:
      recipe:
        created: {required: true, kind: date}
```
"#;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_vault-schema")
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(dir: &Path, args: &[&str]) -> Out {
    run_os(dir, args.iter().map(OsString::from).collect())
}

/// Like `run`, for arguments that are not valid UTF-8.
fn run_os(dir: &Path, args: Vec<OsString>) -> Out {
    // A shell sets PWD on cd, so the child sees the logical path it was started in.
    let o = Command::new(bin())
        .current_dir(dir)
        .env("PWD", dir)
        .args(&args)
        .output()
        .expect("spawn vault-schema");
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

/// Makes every directory under `p` readable again so it can be removed.
fn restore(p: &Path) {
    let is_dir = fs::symlink_metadata(p).map(|m| m.is_dir()).unwrap_or(false);
    if !is_dir {
        return;
    }
    let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o755));
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            restore(&e.path());
        }
    }
}

/// A fixture directory that is restored and removed on drop, even on panic.
struct Fx(PathBuf);

impl Drop for Fx {
    fn drop(&mut self) {
        restore(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> Fx {
    let dir = std::env::temp_dir().join(format!("vs-{}-{name}", std::process::id()));
    restore(&dir);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Fx(dir)
}

fn put(root: &Path, rel: &str, text: &str) -> PathBuf {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, text).unwrap();
    p
}

fn last_line(s: &str) -> &str {
    s.lines().last().unwrap_or("")
}

#[test]
fn clean_vault_exits_0() {
    let fx = fixture("clean");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(d, "Kitchen/Garlic Noodles.md", GOOD_RECIPE);
    put(
        d,
        "Kitchen/Rice.md",
        "---\ntags: [kitchen, reference, rice]\n---\n# Rice\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 0, "stdout:\n{}\nstderr:\n{}", o.stdout, o.stderr);
    assert_eq!(last_line(&o.stdout), "vault-schema: 0 problems in 2 notes");
}

#[test]
fn unescaped_quote_reports_yaml_at_line() {
    let fx = fixture("quote");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/recipe.md",
        "---\ntags: [kitchen, recipe]\ntitle: \"a \"b\" c\"\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    assert!(
        o.stdout.contains("recipe.md:3: frontmatter: invalid YAML"),
        "stdout:\n{}",
        o.stdout
    );
}

#[test]
fn duplicate_key_is_invalid_yaml() {
    let fx = fixture("dup");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/dup.md",
        "---\ncreated: 2026-10-01\ncreated: 2026-10-02\nstatus: made\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    assert!(
        o.stdout.contains("frontmatter: invalid YAML"),
        "stdout:\n{}",
        o.stdout
    );
}

#[test]
fn unclosed_frontmatter() {
    let fx = fixture("unclosed");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/open.md",
        "---\ntags: [kitchen, recipe]\n# no closing fence\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    assert!(
        o.stdout.contains(":1: frontmatter: no closing ---"),
        "stdout:\n{}",
        o.stdout
    );
}

#[test]
fn frontmatter_not_a_mapping() {
    let fx = fixture("notmap");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(d, "Kitchen/list.md", "---\n- a\n---\n");
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    assert!(
        o.stdout.contains("1: frontmatter: not a mapping"),
        "stdout:\n{}",
        o.stdout
    );
}

#[test]
fn synonym_reported_at_its_line_and_suppresses_missing() {
    let fx = fixture("synonym");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/Pasta.md",
        r#"---
tags: [kitchen, recipe, pasta]
status: made
created_date: 2026-10-01
---
"#,
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    assert!(
        o.stdout.contains(":4: created_date: use `created`"),
        "stdout:\n{}",
        o.stdout
    );
    assert!(
        !o.stdout.contains("created: missing"),
        "stdout:\n{}",
        o.stdout
    );
}

#[test]
fn tag_rules() {
    let fx = fixture("tags");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/hashtag.md",
        r##"---
tags: [kitchen, "#recipe"]
created: 2026-10-01
status: made
---
"##,
    );
    put(
        d,
        "Kitchen/nodomain.md",
        r#"---
tags: [recipe, noodles]
created: 2026-10-01
status: made
---
"#,
    );
    put(
        d,
        "Kitchen/twotypes.md",
        "---\ntags: [kitchen, recipe, reference]\n---\n",
    );
    put(
        d,
        "Kitchen/topics.md",
        "---\ntags: [kitchen, recipe, a, b, c, d]\ncreated: 2026-10-01\nstatus: made\n---\n",
    );
    put(d, "Kitchen/scalar.md", "---\ntags: kitchen\n---\n");
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    for want in [
        r##"tags: "#recipe": drop the #"##,
        "no domain tag (one of: kitchen)",
        "2 content-type tags",
        "4 topic tags, max 3",
        "tags: must be a list",
    ] {
        assert!(
            o.stdout.contains(want),
            "missing {want:?}, stdout:\n{}",
            o.stdout
        );
    }
}

#[test]
fn field_rules() {
    let fx = fixture("fields");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/missing.md",
        "---\ntags: [kitchen, recipe]\nstatus: made\n---\n",
    );
    put(
        d,
        "Kitchen/enum.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\nstatus: boiled\n---\n",
    );
    put(
        d,
        "Kitchen/date-short.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-1-5\nstatus: made\n---\n",
    );
    put(
        d,
        "Kitchen/date-month.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-13-01\nstatus: made\n---\n",
    );
    put(
        d,
        "Kitchen/number.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\nstatus: made\nservings: many\n---\n",
    );
    put(
        d,
        "Kitchen/empty.md",
        "---\ntags: [kitchen, recipe]\ncreated:\nstatus: made\n---\n",
    );
    put(
        d,
        "School/Homework 1.md",
        "---\ntags: [course-a, homework]\ndue: 2026-10-01\nparts: x\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen", "School"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    for want in [
        "created: missing (required for recipe)",
        r#"status: "boiled" not allowed (one of: made, want, tweaking)"#,
        r#"created: "2026-1-5" is not a YYYY-MM-DD date"#,
        r#"created: "2026-13-01" is not a YYYY-MM-DD date"#,
        "servings: want number, got string",
        "created: empty (required for recipe)",
        "parts: want list, got string",
    ] {
        assert!(
            o.stdout.contains(want),
            "missing {want:?}, stdout:\n{}",
            o.stdout
        );
    }
}

#[test]
fn outside_scope_global_only() {
    let fx = fixture("outside");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(d, "Home.md", "# Home\n\nNo frontmatter here.\n");
    put(d, "Broken.md", POISON);
    let ok = run(d, &["schema.md", "Home.md"]);
    assert_eq!(ok.code, 0, "stdout:\n{}\nstderr:\n{}", ok.stdout, ok.stderr);
    assert_eq!(last_line(&ok.stdout), "vault-schema: 0 problems in 1 notes");
    let bad = run(d, &["schema.md", "Broken.md"]);
    assert_eq!(bad.code, 1, "stdout:\n{}", bad.stdout);
    assert!(
        bad.stdout.contains("frontmatter: invalid YAML"),
        "stdout:\n{}",
        bad.stdout
    );
}

#[test]
fn longest_scope_wins() {
    let fx = fixture("longest");
    let d = &fx.0;
    put(
        d,
        "schema.md",
        r#"# Scoped

```yaml
root: .
scopes:
  Kitchen:
    domain: [kitchen]
    types:
      recipe:
        created: {required: true, kind: date}
  Kitchen/Baking:
    domain: [baking]
    types:
      recipe:
        created: {required: true, kind: date}
```
"#,
    );
    put(
        d,
        "Kitchen/Baking/Bread.md",
        "---\ntags: [baking, recipe]\ncreated: 2026-10-01\n---\n",
    );
    put(
        d,
        "Kitchen/Soup.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 0, "stdout:\n{}\nstderr:\n{}", o.stdout, o.stderr);
    assert_eq!(last_line(&o.stdout), "vault-schema: 0 problems in 2 notes");
}

#[test]
fn summary_counts_by_kind() {
    let fx = fixture("summary");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/a.md",
        "---\ntags: [kitchen]\ntags: [recipe]\n---\n",
    );
    put(
        d,
        "Kitchen/c.md",
        r##"---
tags: [kitchen, "#recipe"]
created: 2026-10-01
status: made
---
"##,
    );
    put(
        d,
        "Kitchen/d.md",
        "---\ntags: [kitchen, recipe, a, b, c, d]\ncreated: 2026-10-01\nstatus: made\n---\n",
    );
    put(
        d,
        "Kitchen/e.md",
        "---\ntags: [kitchen, recipe]\ncreated_date: 2026-10-01\nstatus: made\n---\n",
    );
    put(d, "Kitchen/f.md", GOOD_RECIPE);
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}", o.stdout);
    assert_eq!(
        last_line(&o.stdout),
        "vault-schema: 4 problems in 4 of 5 notes (yaml 1, tags 2, synonym 1)"
    );
}

#[test]
fn schema_errors_exit_2() {
    let fx = fixture("schemaerr");
    let d = &fx.0;
    put(d, "Kitchen/x.md", GOOD_RECIPE);
    let cases: [(&str, &str, &str); 5] = [
        ("no-fence.md", "# no fence here\n", "no yaml block"),
        (
            "unknown-key.md",
            "# S\n\n```yaml\nroot: .\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    scope: x\n    types:\n      reference: {}\n```\n",
            "unknown key scope",
        ),
        (
            "kind.md",
            "# S\n\n```yaml\nroot: .\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    types:\n      recipe:\n        created: {kind: datetime}\n```\n",
            "datetime",
        ),
        (
            "exclude-dotdot.md",
            "# S\n\n```yaml\nroot: .\nexclude: [../x]\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    types:\n      reference: {}\n```\n",
            "..",
        ),
        (
            "alias-field.md",
            "# S\n\n```yaml\nroot: .\nsynonyms:\n  captured: created\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    types:\n      recipe:\n        captured: {kind: string}\n```\n",
            "both a synonym and a field",
        ),
    ];
    for (file, text, want) in cases {
        put(d, file, text);
        let o = run(d, &[file, "Kitchen"]);
        assert_eq!(
            o.code, 2,
            "{file}: stdout:\n{}\nstderr:\n{}",
            o.stdout, o.stderr
        );
        assert!(
            o.stdout.is_empty(),
            "{file}: stdout not empty:\n{}",
            o.stdout
        );
        assert!(
            o.stderr.contains("vault-schema: schema:"),
            "{file}: stderr:\n{}",
            o.stderr
        );
        assert!(
            o.stderr.contains(want),
            "{file}: want {want:?}, stderr:\n{}",
            o.stderr
        );
    }
    put(d, "schema.md", SCHEMA);
    let outside = std::env::temp_dir().to_string_lossy().into_owned();
    let o = run(d, &["schema.md", &outside]);
    assert_eq!(o.code, 2, "stdout:\n{}\nstderr:\n{}", o.stdout, o.stderr);
    assert!(o.stdout.is_empty(), "stdout not empty:\n{}", o.stdout);
    assert!(
        o.stderr.contains("is outside the schema root"),
        "stderr:\n{}",
        o.stderr
    );
}

#[test]
fn single_file_arg() {
    let fx = fixture("single");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(d, "Kitchen/good.md", GOOD_RECIPE);
    put(d, "Kitchen/bad.md", POISON);
    let ok = run(d, &["schema.md", "Kitchen/good.md"]);
    assert_eq!(ok.code, 0, "stdout:\n{}\nstderr:\n{}", ok.stdout, ok.stderr);
    assert_eq!(last_line(&ok.stdout), "vault-schema: 0 problems in 1 notes");
    let bad = run(d, &["schema.md", "Kitchen/bad.md"]);
    assert_eq!(bad.code, 1, "stdout:\n{}", bad.stdout);
    assert!(
        bad.stdout.contains("bad.md:2: frontmatter: invalid YAML"),
        "stdout:\n{}",
        bad.stdout
    );
    assert!(!bad.stdout.contains("good.md"), "stdout:\n{}", bad.stdout);
    assert_eq!(
        last_line(&bad.stdout),
        "vault-schema: 1 problems in 1 of 1 notes (yaml 1)"
    );
}

#[test]
fn never_opens_skipped_paths() {
    let fx = fixture("invariant");
    let d = fx.0.clone();
    put(&d, "schema.md", INVARIANT_SCHEMA);
    for rel in [
        "Private/deep/n.md",
        ".obsidian/x.md",
        ".trash/y.md",
        "Kitchen/.hidden/z.md",
        "Kitchen/Templates/t.md",
        "Kitchen/node_modules/m.md",
        "Kitchen/d.excalidraw.md",
        "Kitchen/bad.md",
    ] {
        put(&d, rel, POISON);
    }

    // Liveness control: the poison is visible when the walk is allowed to see it.
    let control = run(&d, &["schema.md", "Kitchen/bad.md"]);
    assert_eq!(
        control.code, 1,
        "control: poison must be visible\n{}",
        control.stdout
    );
    fs::rename(d.join("Kitchen/bad.md"), d.join("Kitchen/bad.txt")).unwrap();

    // (a) Symlinks into the excluded folder are never followed.
    symlink("../Private/deep/n.md", d.join("Kitchen/link.md")).unwrap();
    symlink("../Private", d.join("Kitchen/linkdir")).unwrap();
    for arg in [".", "Kitchen/link.md", "Kitchen/linkdir"] {
        let o = run(&d, &["schema.md", arg]);
        assert_eq!(
            o.code, 0,
            "arg {arg:?}: stdout:\n{}\nstderr:\n{}",
            o.stdout, o.stderr
        );
        assert!(
            !o.stdout.contains("n.md"),
            "arg {arg:?} leaked:\n{}",
            o.stdout
        );
    }

    // (b) Private is unreadable, so any read of it shows up as an io problem.
    fs::set_permissions(d.join("Private"), fs::Permissions::from_mode(0o000)).unwrap();
    let abs = d.to_string_lossy().into_owned();
    let mut forms: Vec<String> = [
        ".",
        "Private",
        "private",
        "PRIVATE/",
        "./Private/deep/n.md",
        "Kitchen/../Private/deep",
        ".obsidian",
        ".obsidian/x.md",
        "Kitchen/.hidden/z.md",
        "Kitchen/Templates/t.md",
        "kitchen/templates",
        "Kitchen/node_modules",
        "Kitchen/d.excalidraw.md",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    forms.push(abs.clone());
    forms.push(format!("{abs}/Private/deep/n.md"));
    for arg in &forms {
        let o = run(&d, &["schema.md", arg]);
        assert_eq!(
            o.code, 0,
            "arg {arg:?}: stdout:\n{}\nstderr:\n{}",
            o.stdout, o.stderr
        );
        for bad in [
            "n.md",
            "x.md",
            "y.md",
            "z.md",
            "t.md",
            "m.md",
            "excalidraw",
            "dir:",
        ] {
            assert!(
                !o.stdout.contains(bad),
                "arg {arg:?} leaked {bad}:\n{}",
                o.stdout
            );
        }
    }
}

#[test]
fn exclude_is_relative_to_root() {
    let fx = fixture("relroot");
    let vault = fx.0.join("Private").join("vault");
    put(&vault, "schema.md", EXCLUDE_SCHEMA);
    put(&vault, "Kitchen/bad.md", POISON);
    let rel = run(&vault, &["schema.md", "Kitchen"]);
    assert_eq!(
        rel.code, 1,
        "stdout:\n{}\nstderr:\n{}",
        rel.stdout, rel.stderr
    );
    assert!(
        rel.stdout.contains("bad.md:2: frontmatter: invalid YAML"),
        "stdout:\n{}",
        rel.stdout
    );
    let schema_abs = vault.join("schema.md");
    let note_abs = vault.join("Kitchen/bad.md");
    let abs = run(
        &vault,
        &[schema_abs.to_str().unwrap(), note_abs.to_str().unwrap()],
    );
    assert_eq!(
        abs.code, 1,
        "stdout:\n{}\nstderr:\n{}",
        abs.stdout, abs.stderr
    );
}

const NESTED_SCHEMA: &str = r#"# Nested schema

```yaml
root: .
scopes:
  Kitchen:
    domain: [kitchen]
    types:
      reference: {}
  Kitchen/Code:
    domain: [code]
    types:
      reference: {}
```
"#;

#[test]
fn nested_git_repos_are_skipped() {
    let fx = fixture("nested");
    let d = &fx.0;
    put(d, "schema.md", NESTED_SCHEMA);
    put(d, ".git/HEAD", "ref\n");
    put(d, "Kitchen/proj/.git/HEAD", "ref\n");
    put(d, "Kitchen/proj/README.md", "# Proj\n");
    put(d, "Kitchen/wt/.git", "gitdir: x\n");
    put(d, "Kitchen/wt/n.md", POISON);
    // A scope folder that is itself a repo is still checked.
    put(d, "Kitchen/Code/.git", "gitdir: y\n");
    put(d, "Kitchen/Code/bad.md", POISON);
    let all = run(d, &["schema.md", "."]);
    assert_eq!(
        all.code, 1,
        "stdout:\n{}\nstderr:\n{}",
        all.stdout, all.stderr
    );
    assert!(
        all.stdout.contains("Code/bad.md:2: frontmatter"),
        "stdout:\n{}",
        all.stdout
    );
    assert!(
        !all.stdout.contains("proj/"),
        "proj reported:\n{}",
        all.stdout
    );
    assert!(!all.stdout.contains("wt/"), "wt reported:\n{}", all.stdout);
    assert!(
        all.stderr
            .contains("vault-schema: skipped ./Kitchen/proj (git repo)"),
        "stderr:\n{}",
        all.stderr
    );
    assert!(
        all.stderr
            .contains("vault-schema: skipped ./Kitchen/wt (git repo)"),
        "stderr:\n{}",
        all.stderr
    );
    let one = run(d, &["schema.md", "Kitchen/wt/n.md"]);
    assert_eq!(
        one.code, 0,
        "stdout:\n{}\nstderr:\n{}",
        one.stdout, one.stderr
    );
    assert!(
        one.stderr.contains("skipped Kitchen/wt/n.md (git repo)"),
        "stderr:\n{}",
        one.stderr
    );
}

#[test]
fn breaker_tags_are_case_insensitive_like_obsidian() {
    // Obsidian treats #Kitchen and #kitchen as one tag.
    let fx = fixture("tagcase");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/Cap.md",
        "---\ntags: [Kitchen, Recipe]\ncreated: 2026-10-01\nstatus: made\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 0, "capitalised tags flagged:\n{}", o.stdout);
}

#[test]
fn breaker_sigpipe_does_not_panic() {
    // Many problems, and the reader closes after one line. A panic on the
    // broken pipe exits 101.
    let fx = fixture("sigpipe");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    let tags: Vec<String> = (0..20000).map(|i| format!("\"#t{i}\"")).collect();
    put(
        d,
        "Kitchen/Many.md",
        &format!(
            "---\ntags: [kitchen, recipe, {}]\ncreated: 2026-10-01\nstatus: made\n---\n",
            tags.join(", ")
        ),
    );
    let mut child = Command::new(bin())
        .current_dir(d)
        .env("PWD", d)
        .args(["schema.md", "Kitchen"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn vault-schema");
    {
        use std::io::{BufRead, BufReader};
        let mut first = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut first)
            .unwrap();
    }
    let st = child.wait().unwrap();
    assert_ne!(st.code(), Some(101), "panicked on a closed stdout");
}

#[test]
fn symlink_args_never_resolve_into_excluded() {
    let fx = fixture("symarg");
    let d = &fx.0;
    put(d, "schema.md", INVARIANT_SCHEMA);
    put(d, "Private/deep/n.md", POISON);
    put(d, "Kitchen/ok.md", GOOD_RECIPE);
    symlink("../Private/deep/n.md", d.join("Kitchen/link.md")).unwrap();
    symlink("../Private", d.join("Kitchen/linkdir")).unwrap();
    // Private is unreadable, so a resolve into it fails with permission denied.
    fs::set_permissions(d.join("Private"), fs::Permissions::from_mode(0o000)).unwrap();
    for arg in [
        "Kitchen/link.md",
        "Kitchen/linkdir",
        "Kitchen/linkdir/deep/n.md",
    ] {
        let o = run(d, &["schema.md", arg]);
        assert_eq!(
            o.code, 0,
            "arg {arg:?}: stdout:\n{}\nstderr:\n{}",
            o.stdout, o.stderr
        );
        assert!(
            o.stderr.contains("skipped"),
            "arg {arg:?}: stderr:\n{}",
            o.stderr
        );
        assert!(
            !o.stderr.contains("cannot resolve"),
            "arg {arg:?} resolved:\n{}",
            o.stderr
        );
    }
}

#[test]
fn breaker_fifo_named_md_does_not_hang() {
    // An explicit argument that is a FIFO named *.md used to block forever in read.
    let fx = fixture("fifo");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    fs::create_dir_all(d.join("Kitchen")).unwrap();
    let st = Command::new("mkfifo")
        .arg(d.join("Kitchen/Pipe.md"))
        .status()
        .unwrap();
    assert!(st.success());
    let mut child = Command::new(bin())
        .current_dir(d)
        .env("PWD", d)
        .args(["schema.md", "Kitchen/Pipe.md"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn vault-schema");
    let start = std::time::Instant::now();
    let finished = loop {
        if child.try_wait().unwrap().is_some() {
            break true;
        }
        if start.elapsed() > std::time::Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(finished, "hung reading a FIFO named *.md");
}

#[test]
fn breaker_non_utf8_argument_is_exit_2_not_a_panic() {
    let fx = fixture("nonutf8");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    let mut bad = b"Kitchen/".to_vec();
    bad.push(0xff);
    bad.extend_from_slice(b".md");
    let o = run_os(
        d,
        vec![OsString::from("schema.md"), OsString::from_vec(bad)],
    );
    // A panic exits 101. APFS refuses such a name, so exit 2 is the expected result.
    assert_ne!(
        o.code, 101,
        "panicked on a non-UTF-8 argument:\n{}",
        o.stderr
    );
    assert_ne!(o.code, -1, "killed by a signal:\n{}", o.stderr);
}

#[test]
fn breaker_values_check_ignores_a_mapping_value() {
    let fx = fixture("valmap");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/m.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\nstatus: {x: made}\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "a mapping passed a values list:\n{}", o.stdout);
}

#[test]
fn breaker_values_check_ignores_a_null_list_item() {
    let fx = fixture("valnull");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/n.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\nstatus: [made, ~]\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(
        o.code, 1,
        "a null list item passed a values list:\n{}",
        o.stdout
    );
}

#[test]
fn breaker_line_number_for_spaced_colon_key() {
    // `status : nope` is valid YAML and is on file line 4.
    let fx = fixture("spaced");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/Sp.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\nstatus : nope\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert!(
        o.stdout.contains("Sp.md:4: status:"),
        "wrong line:\n{}",
        o.stdout
    );
}

#[test]
fn breaker_line_number_for_quoted_key() {
    // `"status": nope` is valid YAML and is on file line 4.
    let fx = fixture("quotedkey");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(
        d,
        "Kitchen/Qk.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\n\"status\": nope\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert!(
        o.stdout.contains("Qk.md:4: status:"),
        "wrong line:\n{}",
        o.stdout
    );
}

#[test]
fn breaker_overlapping_args_report_each_note_once() {
    // A folder and a note inside it: the note is checked once.
    let fx = fixture("overlap");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    put(d, "Kitchen/Soup.md", GOOD_RECIPE);
    put(
        d,
        "Kitchen/Bad.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\nstatus: nope\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen", "Kitchen/Bad.md"]);
    let hits = o.stdout.lines().filter(|l| l.contains(": status:")).count();
    assert_eq!(hits, 1, "one bad note printed {hits} times:\n{}", o.stdout);
    assert_eq!(
        last_line(&o.stdout),
        "vault-schema: 1 problems in 1 of 2 notes (value 1)"
    );
}

#[test]
fn breaker_scopes_differing_only_by_case_are_a_schema_error() {
    // Kitchen and kitchen name one folder. Picking one silently is a schema error.
    let fx = fixture("scopecase");
    let d = &fx.0;
    put(
        d,
        "schema.md",
        "# Schema\n\n```yaml\nroot: .\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    types:\n      reference: {}\n  kitchen:\n    domain: [other]\n    types:\n      reference: {}\n```\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(
        o.code, 2,
        "two scopes for one folder accepted:\n{}",
        o.stdout
    );
    assert!(
        o.stderr.contains("name the same folder"),
        "stderr:\n{}",
        o.stderr
    );
}

#[test]
fn date_must_exist() {
    let fx = fixture("realdate");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    for (i, date) in ["2026-02-31", "2026-04-31", "2026-01-32", "2025-02-29"]
        .iter()
        .enumerate()
    {
        put(
            d,
            &format!("Kitchen/bad{i}.md"),
            &format!("---\ntags: [kitchen, recipe]\ncreated: {date}\nstatus: made\n---\n"),
        );
    }
    put(
        d,
        "Kitchen/ok1.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2024-02-29\nstatus: made\n---\n",
    );
    put(
        d,
        "Kitchen/ok2.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-12-31\nstatus: made\n---\n",
    );
    let o = run(d, &["schema.md", "Kitchen"]);
    for date in ["2026-02-31", "2026-04-31", "2026-01-32", "2025-02-29"] {
        assert!(
            o.stdout
                .contains(&format!("\"{date}\" is not a YYYY-MM-DD date")),
            "{date} accepted:\n{}",
            o.stdout
        );
    }
    assert!(
        !o.stdout.contains("ok1.md") && !o.stdout.contains("ok2.md"),
        "valid dates flagged:\n{}",
        o.stdout
    );
}

#[test]
fn breaker_closed_stderr_does_not_panic_during_skip_messages() {
    // Skip lines go to stderr. A reader that closes after one line (`| head -1`)
    // must not turn the run into a panic (exit 101).
    use std::io::{BufRead, BufReader};
    let fx = fixture("closedstderr");
    let d = &fx.0;
    put(d, "schema.md", SCHEMA);
    for i in 0..3000 {
        fs::create_dir_all(d.join(format!("Kitchen/r{i}/.git"))).unwrap();
    }
    let mut child = Command::new(bin())
        .current_dir(d)
        .env("PWD", d)
        .args(["schema.md", "Kitchen"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn vault-schema");
    let mut reader = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.contains("(git repo)"), "first stderr line:\n{line}");
    drop(reader);
    let status = child.wait().expect("wait for vault-schema");
    assert_eq!(
        status.code(),
        Some(0),
        "stderr closed early and the run did not exit 0"
    );
}

#[test]
fn breaker_types_differing_only_by_case_are_a_schema_error() {
    // recipe and Recipe match the same tag, so `find` would pick one silently.
    let fx = fixture("typecase");
    let d = &fx.0;
    put(
        d,
        "schema.md",
        "# Schema\n\n```yaml\nroot: .\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    types:\n      recipe: {}\n      Recipe: {}\n```\n",
    );
    put(d, "Kitchen/a.md", "---\ntags: [kitchen, recipe]\n---\n");
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 2, "two types for one tag accepted:\n{}", o.stdout);
    assert!(
        o.stderr.contains("recipe") && o.stderr.contains("Recipe"),
        "stderr:\n{}",
        o.stderr
    );
}

fn r3_schema_with_types(types: &str) -> String {
    format!(
        "# Schema\n\n```yaml\nroot: .\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    types:\n{types}```\n"
    )
}

#[test]
fn r3_type_names_must_be_tag_strings() {
    // A name with a stray space or invisible character never matches a real
    // tag, so its fields would be skipped without any error.
    let cases = [
        (
            "trail",
            "      recipe: {}\n      \"recipe \": {status: {required: true}}\n",
        ),
        (
            "lead",
            "      recipe: {}\n      \" recipe\": {status: {required: true}}\n",
        ),
        (
            "nbsp",
            "      recipe: {}\n      \"recipe\u{a0}\": {status: {required: true}}\n",
        ),
        (
            "zwsp",
            "      recipe: {}\n      \"\u{200b}recipe\": {status: {required: true}}\n",
        ),
        ("alone", "      \"recipe \": {}\n"),
    ];
    for (label, types) in cases {
        let fx = fixture(&format!("r3type-{label}"));
        let d = &fx.0;
        put(d, "schema.md", &r3_schema_with_types(types));
        put(
            d,
            "Kitchen/Soup.md",
            "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\n---\n# Soup\n",
        );
        let o = run(d, &["schema.md", "Kitchen"]);
        assert_eq!(
            o.code, 2,
            "{label}: stdout:\n{}\nstderr:\n{}",
            o.stdout, o.stderr
        );
        assert!(
            o.stdout.is_empty(),
            "{label}: stdout not empty:\n{}",
            o.stdout
        );
        assert!(
            o.stderr.contains("vault-schema: schema:"),
            "{label}: stderr:\n{}",
            o.stderr
        );
        assert!(
            o.stderr.contains("Kitchen"),
            "{label}: stderr:\n{}",
            o.stderr
        );
    }
}

#[test]
fn r3_scope_under_a_repo_ancestor_is_checked() {
    // The umbrella layout: the vault root is its own repo and a scope sits below it.
    let fx = fixture("r3ancestor");
    let d = &fx.0;
    put(
        d,
        "schema.md",
        "# Schema\n\n```yaml\nroot: .\nscopes:\n  Vault/Kitchen:\n    domain: [kitchen]\n    types:\n      recipe:\n        status: {required: true}\n```\n",
    );
    put(d, "Vault/.git/HEAD", "ref\n");
    put(
        d,
        "Vault/Kitchen/bad.md",
        "---\ntags: [kitchen, recipe]\ncreated: 2026-10-01\n---\n# Bad\n",
    );
    let all = run(d, &["schema.md", "."]);
    assert_eq!(
        all.code, 1,
        "stdout:\n{}\nstderr:\n{}",
        all.stdout, all.stderr
    );
    assert!(
        all.stdout
            .contains("Vault/Kitchen/bad.md:1: status: missing (required for recipe)"),
        "stdout:\n{}",
        all.stdout
    );
    assert!(
        !all.stderr.contains("skipped Vault"),
        "scope ancestor skipped:\n{}",
        all.stderr
    );
    let one = run(d, &["schema.md", "Vault/Kitchen/bad.md"]);
    assert_eq!(
        one.code, 1,
        "stdout:\n{}\nstderr:\n{}",
        one.stdout, one.stderr
    );
    assert!(
        one.stdout
            .contains("Vault/Kitchen/bad.md:1: status: missing (required for recipe)"),
        "stdout:\n{}",
        one.stdout
    );
    assert!(
        !one.stderr.contains("(git repo)"),
        "stderr:\n{}",
        one.stderr
    );
}

const RARE_SCHEMA: &str = r#"# Rare schema

```yaml
root: .
exclude: [Kitchen/Archive]
scopes:
  Kitchen:
    domain: [kitchen, bakery]
    min_uses: 3
    topics: [pasta]
    types:
      recipe: {}
      reference: {}
```
"#;

fn rare_fixture(name: &str) -> Fx {
    let fx = fixture(name);
    let d = &fx.0;
    put(d, "schema.md", RARE_SCHEMA);
    // zesty: a and b (b names it twice, still one note) = 2 notes.
    put(
        d,
        "Kitchen/a.md",
        "---\ntags: [kitchen, recipe, zesty, pasta]\n---\n",
    );
    put(
        d,
        "Kitchen/b.md",
        "---\ntags: [kitchen, recipe, zesty, zesty, \"#Hearty\"]\n---\n",
    );
    // hearty: b (via #Hearty), c, d = 3 notes, so it is clean everywhere.
    put(
        d,
        "Kitchen/c.md",
        "---\ntags: [kitchen, recipe, hearty]\n---\n",
    );
    put(
        d,
        "Kitchen/d.md",
        "---\ntags: [kitchen, recipe, hearty]\n---\n",
    );
    // bakery is a domain tag: used once, never rare.
    put(d, "Kitchen/e.md", "---\ntags: [bakery, recipe]\n---\n");
    // Excluded folder: its zesty notes must not count toward k.
    put(
        d,
        "Kitchen/Archive/x1.md",
        "---\ntags: [kitchen, recipe, zesty]\n---\n",
    );
    put(
        d,
        "Kitchen/Archive/x2.md",
        "---\ntags: [kitchen, recipe, zesty]\n---\n",
    );
    put(
        d,
        "Kitchen/Archive/x3.md",
        "---\ntags: [kitchen, recipe, zesty]\n---\n",
    );
    // Nested repo under the scope: its notes must not count toward k either.
    put(d, "Kitchen/Sub/.git/HEAD", "ref\n");
    put(
        d,
        "Kitchen/Sub/s1.md",
        "---\ntags: [kitchen, recipe, zesty]\n---\n",
    );
    fx
}

#[test]
fn rare_topic_tags_used_below_min_uses_are_flagged() {
    let fx = rare_fixture("rare-dir");
    let d = &fx.0;
    let o = run(d, &["schema.md", "Kitchen"]);
    assert_eq!(o.code, 1, "stdout:\n{}\nstderr:\n{}", o.stdout, o.stderr);
    for want in [
        "Kitchen/a.md:2: tags: \"zesty\" is used by 2 notes and isn't in the topic list — reuse an existing tag, or add it to the schema's topics",
        "Kitchen/b.md:2: tags: \"zesty\" is used by 2 notes and isn't in the topic list — reuse an existing tag, or add it to the schema's topics",
        "Kitchen/b.md:2: tags: \"#Hearty\": drop the #",
    ] {
        assert!(
            o.stdout.contains(want),
            "missing {want:?}, stdout:\n{}",
            o.stdout
        );
    }
    for clean in ["pasta", "hearty", "bakery", "Archive", "Sub"] {
        assert!(
            !o.stdout.contains(clean),
            "{clean} must not be flagged or named:\n{}",
            o.stdout
        );
    }
    assert_eq!(
        last_line(&o.stdout),
        "vault-schema: 3 problems in 2 of 5 notes (tags 1, rare 2)"
    );
}

#[test]
fn rare_single_file_counts_the_whole_scope() {
    let fx = rare_fixture("rare-single");
    let d = &fx.0;
    // One note of the pair: k must still be 2, counted from the scope.
    let bad = run(d, &["schema.md", "Kitchen/a.md"]);
    assert_eq!(
        bad.code, 1,
        "stdout:\n{}\nstderr:\n{}",
        bad.stdout, bad.stderr
    );
    assert!(
        bad.stdout.contains(
            "Kitchen/a.md:2: tags: \"zesty\" is used by 2 notes and isn't in the topic list"
        ),
        "stdout:\n{}",
        bad.stdout
    );
    assert_eq!(
        last_line(&bad.stdout),
        "vault-schema: 1 problems in 1 of 1 notes (rare 1)"
    );
    // The counting walk is quiet: no skip notices for the nested repo.
    assert!(!bad.stderr.contains("git repo"), "stderr:\n{}", bad.stderr);
    // A tag used by 3 notes in the scope is clean for one note alone.
    let ok = run(d, &["schema.md", "Kitchen/c.md"]);
    assert_eq!(ok.code, 0, "stdout:\n{}\nstderr:\n{}", ok.stdout, ok.stderr);
    assert_eq!(last_line(&ok.stdout), "vault-schema: 0 problems in 1 notes");
}

#[test]
fn rare_schema_errors_exit_2() {
    let fx = fixture("rare-schema-err");
    let d = &fx.0;
    put(d, "Kitchen/x.md", GOOD_RECIPE);
    let cases: [(&str, &str, &str); 7] = [
        ("zero.md", "min_uses: 0", "min_uses"),
        ("negative.md", "min_uses: -1", "min_uses"),
        ("fraction.md", "min_uses: 2.5", "min_uses"),
        ("text.md", "min_uses: many", "min_uses"),
        (
            "domain-topic.md",
            "min_uses: 3\n    topics: [kitchen]",
            "also a domain or type tag",
        ),
        (
            "type-topic.md",
            "min_uses: 3\n    topics: [Recipe]",
            "also a domain or type tag",
        ),
        (
            "space-topic.md",
            "min_uses: 2\n    topics: [\"noodles \"]",
            "topic",
        ),
    ];
    for (file, body, want) in cases {
        let text = format!(
            "# S\n\n```yaml\nroot: .\nscopes:\n  Kitchen:\n    domain: [kitchen]\n    {body}\n    types:\n      recipe: {{}}\n```\n"
        );
        put(d, file, &text);
        let o = run(d, &[file, "Kitchen"]);
        assert_eq!(
            o.code, 2,
            "{file}: stdout:\n{}\nstderr:\n{}",
            o.stdout, o.stderr
        );
        assert!(
            o.stdout.is_empty(),
            "{file}: stdout not empty:\n{}",
            o.stdout
        );
        assert!(
            o.stderr.contains("vault-schema: schema:"),
            "{file}: stderr:\n{}",
            o.stderr
        );
        assert!(
            o.stderr.contains(want),
            "{file}: want {want:?}, stderr:\n{}",
            o.stderr
        );
    }
}

#[test]
fn rare_nested_scope_notes_do_not_count_for_parent() {
    // The parent scope counts only its own notes; K.md belongs to the child scope.
    let fx = fixture("rare-nested");
    let d = &fx.0;
    put(
        d,
        "schema.md",
        "# Nested\n\n```yaml\nroot: .\nscopes:\n  vault:\n    domain: [kitchen, bakery]\n    min_uses: 2\n    types:\n      recipe: {}\n      reference: {}\n  vault/Kitchen:\n    domain: [kitchen, bakery]\n    types:\n      recipe: {}\n      reference: {}\n```\n",
    );
    put(
        d,
        "vault/P.md",
        "---\ntags: [kitchen, recipe, zesty]\n---\n",
    );
    put(
        d,
        "vault/Kitchen/K.md",
        "---\ntags: [kitchen, recipe, zesty]\n---\n",
    );
    let o = run(d, &["schema.md", "vault/P.md"]);
    assert_eq!(o.code, 1, "stdout:\n{}\nstderr:\n{}", o.stdout, o.stderr);
    assert!(
        o.stdout.contains(
            "vault/P.md:2: tags: \"zesty\" is used by 1 note and isn't in the topic list"
        ),
        "stdout:\n{}",
        o.stdout
    );
}
