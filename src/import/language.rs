//! Conservative, bounded language guessing for clipboard code.
pub fn guess(text: &str) -> Option<&'static str> {
    let (fence, body) = super::unfence(text);
    if let Some(name) = fence
        .and_then(|s| s.split_whitespace().next())
        .and_then(alias)
    {
        return Some(name);
    }
    let body = super::sample(body, 64_000);
    let s = body.trim();
    if s.is_empty() {
        return None;
    }
    let l = s.to_ascii_lowercase();
    let has = |needle: &str| l.contains(needle);
    let starts = |needle: &str| l.starts_with(needle);
    if starts("diff --git ") || (starts("--- ") && has("\n+++ ")) || starts("@@ -") {
        return Some("diff");
    }
    if looks_like_dockerfile(s) {
        return Some("dockerfile");
    }
    if looks_like_traceback(s) {
        return Some("text");
    }
    if starts("#!/") {
        return if has("python") {
            Some("python")
        } else {
            Some("shell")
        };
    }
    if starts("<!doctype html")
        || starts("<html")
        || (starts("<div") && has("</div>"))
        || starts("<body")
    {
        return Some("html");
    }
    if (starts("{") || starts("["))
        && super::preflight::json(s).is_ok()
        && serde_json::from_str::<serde_json::Value>(s).is_ok()
    {
        return Some("json");
    }
    if has("select ")
        && has(" from ")
        && (has("__c")
            || has("__r")
            || has("last_n_days")
            || has("next_n_days")
            || has("this_week")
            || (has(" limit ") && (has("__c") || has("__r"))))
    {
        return Some("soql");
    }
    if [
        "create table",
        "alter table",
        "select ",
        "insert into ",
        "update ",
        "delete from ",
        "with recursive ",
    ]
    .iter()
    .any(|k| starts(k) || has(&format!("\n{k}")))
        && (has(";") || has(" from ") || has("create table"))
    {
        return Some("sql");
    }
    if has("@isTest")
        || has("@istest")
        || has("without sharing class ")
        || has("with sharing class ")
        || has("trigger ") && has(" on ")
        || has("system.debug(")
    {
        return Some("apex");
    }
    if has("fn ")
        && (has("let mut ")
            || has("println!")
            || has("->")
            || has("pub fn ")
            || has("&str")
            || has("::"))
        || has("use std::")
        || has("#[derive(")
    {
        return Some("rust");
    }
    if starts("package ") && (has("func ") || has("import (") || has(":= ") || has("fmt.println")) {
        return Some("go");
    }
    if has("def ") && (has(":\n") || starts("def ") || has("\n    "))
        || starts("import ") && has("\nprint(")
        || has("if __name__ ==")
        || starts("from ") && has(" import ")
    {
        return Some("python");
    }
    if has("interface ") && (has(": string") || has(": number") || has(": boolean"))
        || has("type ") && has(" = ") && has(";")
        || has(" as const")
        || has("const ") && (has(": string") || has(": number"))
    {
        return Some("typescript");
    }
    if has("fun ") && (has("val ") || has(": string") || has("println(") || has("fun main("))
        || starts("val ")
    {
        return Some("kotlin");
    }
    if has("func ") && (has("let ") || has("var ") || has("print(") || has("->"))
        || has("import swiftui")
    {
        return Some("swift");
    }
    if has("#include") && (has("std::") || has("<iostream>") || has("cout <<")) || has("std::") {
        return Some("cpp");
    }
    if has("#include") || has("int main(") && has("printf(") {
        return Some("c");
    }
    if has("using system")
        || has("namespace ") && (has("console.writeline") || has("public class"))
        || has("console.writeline(")
    {
        return Some("csharp");
    }
    if has("system.out.println")
        || has("public static void main")
        || has("import java.")
        || has("public class ") && has(" void ")
    {
        return Some("java");
    }
    if has("console.log(")
        || has("=>")
        || (has("function ") && has("{"))
        || (starts("const ") || starts("let ")) && has(" = ") && has(";")
        || has("require(")
        || has("export default ")
    {
        return Some("javascript");
    }
    if (has("resource \"")
        || has("variable \"")
        || has("provider \"")
        || has("module \"")
        || has("output \""))
        && has("{")
        && has("=")
    {
        return Some("hcl");
    }
    if starts("$ ")
        || starts("export ") && has("=")
        || starts("echo ")
        || starts("sudo ")
        || has("\nfi") && has("then")
        || has(" | grep ")
    {
        return Some("shell");
    }
    if (starts("[") && has("]\n") && has(" = ")) || (has("\n[") && has("]\n") && has(" = ")) {
        return Some("toml");
    }
    if has("{")
        && has("}")
        && (has("color:")
            || has("display:")
            || has("margin:")
            || has("font-size:")
            || has("background:"))
    {
        return Some("css");
    }
    if looks_like_yaml(s) {
        return Some("yaml");
    }
    None
}

/// Lines that announce themselves as an RFC 822 style email header, which read as flat
/// "key: value" pairs but are never YAML.
const EMAIL_HEADERS: &[&str] = &[
    "from:",
    "to:",
    "cc:",
    "bcc:",
    "subject:",
    "date:",
    "reply-to:",
];

/// A manifest key common enough across real YAML (package.json-ish, Compose, OpenAPI, CI
/// configs) that a couple of them in flat "key: value" lines is itself decent evidence, even
/// without nesting, a list or a quoted value.
const YAML_KNOWN_KEYS: &[&str] = &[
    "name",
    "version",
    "services",
    "image",
    "ports",
    "environment",
    "volumes",
    "networks",
    "depends_on",
    "scripts",
    "type",
    "openapi",
    "swagger",
    "paths",
    "info",
    "title",
    "description",
    "author",
    "license",
    "main",
    "build",
    "command",
    "entrypoint",
    "stages",
    "jobs",
    "on",
    "env",
    "with",
    "uses",
    "run",
];

/// A flat "key: value" note (a meeting's attendee list, an invoice in someone's own words) is
/// not YAML just because it has a couple of colons; real YAML has structure (nesting, a list, a
/// flow collection or a quoted/typed value) or uses config-manifest-shaped keys.
fn looks_like_yaml(s: &str) -> bool {
    // Only an email's own two most distinctive headers decide that the block is an email, so
    // an ordinary "date:" or "to:" line elsewhere is not penalised for sharing a header's name.
    let is_email = s.lines().take(6).any(|l| {
        let t = l.trim_start().to_ascii_lowercase();
        t.starts_with("from:") || t.starts_with("subject:")
    });
    let mut pairs = 0;
    let mut structured = false;
    let mut known_hits = 0;
    let mut base_indent: Option<usize> = None;
    for line in s.lines().take(20) {
        let trimmed = line.trim_start().to_ascii_lowercase();
        if is_email && EMAIL_HEADERS.iter().any(|h| trimmed.starts_with(h)) {
            continue;
        }
        let t = line.trim();
        if t.starts_with("- ") || t == "-" {
            structured = true;
        }
        let Some((k, v)) = t.split_once(':') else {
            continue;
        };
        if k.is_empty() || k.contains(char::is_whitespace) || !(v.is_empty() || v.starts_with(' '))
        {
            continue;
        }
        pairs += 1;
        let indent = line.len() - line.trim_start().len();
        match base_indent {
            Some(base) if indent > base => structured = true,
            Some(_) => {}
            None => base_indent = Some(indent),
        }
        let value = v.trim();
        if value.starts_with(['"', '\'', '[', '{']) {
            structured = true;
        }
        if YAML_KNOWN_KEYS.contains(&k.to_ascii_lowercase().as_str()) {
            known_hits += 1;
        }
    }
    pairs >= 2 && (structured || known_hits >= 2)
}

const DOCKER_INSTRUCTIONS: &[&str] = &[
    "FROM",
    "RUN",
    "CMD",
    "COPY",
    "ADD",
    "WORKDIR",
    "ENV",
    "EXPOSE",
    "ENTRYPOINT",
    "ARG",
    "LABEL",
    "USER",
    "VOLUME",
    "HEALTHCHECK",
    "ONBUILD",
    "STOPSIGNAL",
    "SHELL",
    "MAINTAINER",
];

/// A Dockerfile: it starts with `FROM` and has at least one more instruction keyword at the
/// start of a line (case matters; these are reserved words, not ordinary capitalised words).
fn looks_like_dockerfile(s: &str) -> bool {
    let mut lines = s.lines().filter(|l| !l.trim().is_empty());
    if !lines
        .next()
        .is_some_and(|l| l.trim_start().starts_with("FROM "))
    {
        return false;
    }
    lines
        .filter(|l| {
            let t = l.trim_start();
            DOCKER_INSTRUCTIONS
                .iter()
                .any(|k| t.starts_with(&format!("{k} ")) || t == *k)
        })
        .count()
        >= 1
}

/// A Python traceback, or a Java/JS-style stack trace: recognisable boilerplate, not prose.
fn looks_like_traceback(s: &str) -> bool {
    s.contains("Traceback (most recent call last):")
        || s.lines()
            .filter(|l| l.trim_start().starts_with("File \"") && l.contains(", line "))
            .count()
            >= 1
        || s.lines()
            .filter(|l| {
                let t = l.trim_start();
                t.starts_with("at ") && t.contains('(') && t.contains(')')
            })
            .count()
            >= 2
}

pub fn alias(label: &str) -> Option<&'static str> {
    Some(match label.to_ascii_lowercase().as_str() {
        "rs" | "rust" => "rust",
        "ts" | "typescript" | "tsx" => "typescript",
        "js" | "javascript" | "jsx" | "node" => "javascript",
        "py" | "python" | "python3" => "python",
        "go" | "golang" => "go",
        "java" => "java",
        "c" => "c",
        "c++" | "cpp" | "cc" => "cpp",
        "c#" | "cs" | "csharp" => "csharp",
        "apex" => "apex",
        "soql" => "soql",
        "sql" | "postgres" | "mysql" | "sqlite" => "sql",
        "sh" | "bash" | "zsh" | "shell" | "console" => "shell",
        "json" | "jsonc" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "html" => "html",
        "css" => "css",
        "swift" => "swift",
        "kt" | "kotlin" => "kotlin",
        "diff" | "patch" => "diff",
        "hcl" | "terraform" | "tf" => "hcl",
        "dockerfile" | "docker" => "dockerfile",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_a_wide_variety_of_snippets() {
        let cases = [
            ("rust", "fn main() { println!(\"hi\"); }"),
            ("rust", "pub fn add(a: i32) -> i32 { a + 1 }"),
            ("rust", "use std::io;"),
            ("rust", "#[derive(Debug)]\nstruct Foo;"),
            ("go", "package main\nfunc main() { fmt.Println(1) }"),
            ("go", "package server\nimport (\n \"fmt\"\n)"),
            ("go", "package main\nfunc add() int { return 1 }"),
            ("python", "def hello(name):\n    return name"),
            ("python", "from os import path"),
            ("python", "#!/usr/bin/env python3\nprint(1)"),
            ("python", "if __name__ == '__main__':\n    main()"),
            ("typescript", "interface User { name: string; }"),
            ("typescript", "const age: number = 1;"),
            ("typescript", "type Name = string;"),
            ("javascript", "const x = 1;"),
            ("javascript", "console.log('hi')"),
            ("javascript", "function run() { return 1; }"),
            ("javascript", "items.map(x => x + 1)"),
            ("javascript", "export default App"),
            ("java", "import java.util.List;"),
            ("java", "public static void main(String[] args) {}"),
            ("java", "System.out.println(1);"),
            ("c", "#include <stdio.h>\nint main() { printf(\"x\"); }"),
            ("c", "#include <stdlib.h>"),
            ("cpp", "#include <iostream>"),
            ("cpp", "std::vector<int> xs;"),
            ("cpp", "std::cout << 1;"),
            ("csharp", "using System;"),
            ("csharp", "Console.WriteLine(1);"),
            ("csharp", "namespace App { public class A {} }"),
            ("apex", "@isTest\nprivate class Foo {}"),
            ("apex", "public with sharing class Foo {}"),
            ("apex", "System.debug('hello');"),
            ("soql", "SELECT Id FROM Account WHERE X__c = 1"),
            ("soql", "SELECT Name FROM Thing__c LIMIT 10"),
            ("soql", "SELECT A__r.Name FROM X__c"),
            ("sql", "CREATE TABLE users (id INT);"),
            ("sql", "select * from users;"),
            ("sql", "insert into users values (1);"),
            ("sql", "alter table users add name text;"),
            ("shell", "#!/bin/bash\necho hi"),
            ("shell", "echo hello"),
            ("shell", "sudo systemctl status x"),
            ("shell", "export PATH=/bin"),
            ("shell", "cat file | grep foo"),
            ("json", "{\"name\": \"Alice\"}"),
            ("json", "[1, 2, 3]"),
            ("json", "{\"ok\":true}"),
            ("yaml", "name: example\nversion: 1"),
            ("yaml", "services:\n  web: nginx"),
            ("yaml", "tags:\n  - web\n  - api\nname: app"),
            ("yaml", "title: \"My Post\"\ndate: 2024-01-01"),
            ("toml", "[package]\nname = \"example\""),
            ("toml", "[build]\njobs = 4"),
            ("toml", "[dependencies]\nserde = \"1\""),
            ("html", "<!DOCTYPE html><html></html>"),
            ("html", "<div>Hi</div>"),
            ("html", "<html><body></body></html>"),
            ("css", "body { color: red; }"),
            ("css", ".x { display: flex; }"),
            ("css", "#x { margin: 0; }"),
            ("swift", "func greet() -> String { return \"Hi\" }"),
            ("swift", "import SwiftUI"),
            ("swift", "func run() { let x = 1 }"),
            ("kotlin", "fun main() { println(1) }"),
            ("kotlin", "val name = \"Alice\""),
            ("kotlin", "fun run(): String { val x = 1 }"),
            ("diff", "diff --git a/x b/x"),
            ("diff", "--- a/x\n+++ b/x"),
            ("diff", "@@ -1,2 +1,2 @@"),
            (
                "hcl",
                "resource \"aws_s3_bucket\" \"b\" {\n  bucket = \"x\"\n}",
            ),
            ("hcl", "variable \"region\" {\n  default = \"us-east-1\"\n}"),
            (
                "soql",
                "SELECT Id, (SELECT Id FROM Contacts) FROM Account WHERE CreatedDate = LAST_N_DAYS:30",
            ),
            (
                "dockerfile",
                "FROM rust:1.98\nWORKDIR /app\nCOPY . .\nRUN cargo build --release\nCMD [\"./app\"]",
            ),
            (
                "text",
                "Traceback (most recent call last):\n  File \"app.py\", line 10, in <module>\n    main()\nValueError: bad input",
            ),
        ];
        for (want, input) in cases {
            assert_eq!(guess(input), Some(want), "{input}");
        }
        assert_eq!(guess("Please draw a graph of the system."), None);
        assert_eq!(
            guess("The service is ready and the user can proceed."),
            None
        );
        for text in [
            "From: Marko\nTo: Ana\nSubject: Re: invoice\nDate: 3 Dec 2026\n\nHi, the total is 1,200.50, not 1,250.",
            "name: not sure yet\ndate: tomorrow\nplace: somewhere nice",
            "Cijena: 25,00 EUR\nKoličina: 3\nUkupno: 75,00 EUR",
            "Meeting notes\nAttendees: Ana, Marko, Petra\nDecisions: move launch to January, keep scope\nActions: Ana -> contract, Marko -> budget",
            "let me know if you want to select a date; from my side any day works. where should we meet?",
        ] {
            assert_eq!(guess(text), None, "{text}");
        }
    }
}
