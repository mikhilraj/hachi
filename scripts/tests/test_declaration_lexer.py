"""Regression tests for declaration masking and boundary-checker lexing."""

import codecs
import io
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
import unittest
from contextlib import redirect_stdout
from importlib.util import find_spec
from itertools import permutations
from pathlib import Path
from unittest import mock

scripts_dir = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(scripts_dir.parent))
# A regular package named scripts in the caller can shadow this namespace package.
if str(scripts_dir) in (find_spec("scripts").submodule_search_locations or ()):
    from scripts import check_config
else:
    sys.path.insert(0, str(scripts_dir))
    import check_config

scan = check_config._decl_scan_strings_and_comments


OBJECT_SIGNATURES = ("type Fn = () => { a: number }", "type Fn = () => {}",
                     "type Fn = (x: number) => { a: number }")

IMPORT_CALL = 'import("../../../../backend/src")'
REGEX_IMPORT = r'import("..\/..\/..\/..\/backend\/src")'
# Shapes both lexers must read the same way: each import stays runtime code, and each
# regex stays a regex. The cases file carries the wider set for the self-test.
PARITY_IMPORTS = tuple(f"{head}; {IMPORT_CALL}; {tail}" for head, tail in (
    # A method body after an object literal method's return type makes the object a value.
    ("const r = a < ({ m(x: any): x is T { } }) > /re/ / 1", "const z = 1 / 2;"),
    ("const r = a < ({ m(): { a: 1 } { b: 2 } }) > /re/ / 1", "const z = 1 / 2;"),
    # A type literal member can start on the next line after a void type or a signature.
    ("const r = makeFn<{ m(): void\n n: 1 }> / 2", "const z = 1 / 2;"),
    ("const r = makeFn<{ m(): T\n (x): T }> / 2", "const z = 1 / 2;"),
    # A construct signature before a comma makes a computed key's object a type.
    ("const r = a < ((): ({ [K in { new (): T, n: y }]: number }) => 0) > /re/ / 1", "const z = 1 / 2;"),
    # A type can be named as after a type operator; an identifier named keyof still asserts.
    ("const r = makeFn<(x: any) => x is as> / 2", "const z = 1 / 2;"),
    ('const keyof = 1; const r = makeFn<keyof as T> /"/.test(s)', 'const q = "/";'),
))
PARITY_REGEXES = tuple(f"{head} /{REGEX_IMPORT}/.source;" for head in (
    "const r = a < ({ m(): number { b: 2 } }) >",
    "const keyof = 1; const r = a < (keyof as T) >",
))


def method_regex_cases():
    for container, method, prefix, labeled in (
        ("class C", "m()", "const x = 1; ", "{ break lbl; }"),
        ("class C", "m()", "", "{ break lbl; }"),
        ("class C", "m(): void", "const x = 1; ", "{ break lbl; }"),
        ("class C", "get x()", "const y = 1; ", "{ break lbl; }"),
        ("class C", "constructor()", "const y = 1; ", "{ break lbl; }"),
        ("class C", "static", "const x = 1; ", "{ break lbl; }"),
        ("class C", "static", "", "{ break lbl; }"),
        ("const o =", "m()", "const x = 1; ", "{ break lbl; }"),
        ("const o =", "m()", "const x = 1; ", "function f() {}"),
    ):
        yield (f"{container} {{ {method} {{ {prefix}lbl: {labeled} /const z: FakeRegexType = 1/.source }} }}"
               "\nconst y: RealType = 1;")


def lexer_cases(*sections):
    selected = False
    path = Path(__file__).with_name("boundary_lexer.cases")
    for line in path.read_text(encoding="utf-8").splitlines():
        if header := re.fullmatch(r"\[([a-z][a-z0-9-]*)\]", line):
            selected = header.group(1) in sections
        elif selected and line and not line.startswith("#"):
            yield line.replace(r"\n", "\n")


def after_prefix(prefix, statement):
    return prefix + (" " if prefix.endswith(";") else "\n") + statement


def statement_regex_cases(regex_statement):
    for prefix in (
        "type Handler = () => void\ntype Alias = number",
        "type A = Record<string, number>\ntype B = number",
        "declare function f(): void\ntype Alias = number",
        "type Handler = () => void\n{ const b = 2 }",
        "type A = Record<string, number>\n{ const b = 2 }",
        "declare const x: void\n{ const b = 2 }",
        "type Handler = () => void\nloop: { break loop; }",
        "type A = Record<string, number>\nloop: { break loop; }",
        "debugger",
    ):
        yield f"{prefix}\n{regex_statement}"
    for prefix in ("for (;;) { if (ok) break", "outer: for (;;) { if (ok) break outer",
                   "for (;;) { if (ok) continue", "outer: for (;;) { if (ok) continue outer"):
        yield f"{prefix}\n{regex_statement} }}"


class DeclarationLexerTests(unittest.TestCase):
    def test_cpp_visibility_macro_precedes_the_exported_type(self):
        code = """class SDK_PUBLIC ResourceSurface { public: ResourceSurface(); };
struct BOOKS_API View final {};
class SHOP_EXPORT Adapter : Base {};
class SDK_PUBLIC {};
class Normal {};"""
        self.assertEqual([d.name for d in check_config._decl_parse(code, "cpp")],
                         ["ResourceSurface", "View", "Adapter", "SDK_PUBLIC", "Normal"])
        self.assertEqual([d.name for d in check_config._decl_parse("struct BOOKS_API value;", "c")],
                         ["BOOKS_API"])

    def test_goose_nested_comments_raw_strings_and_multiple_results(self):
        sample = r'''/* /* inner */ struct Ghost {} */
struct Book { x: u32 }
type Record = Book;
fn load(record: const Book&) -> bool, Record { return true, record; }
fn main() {
    let doc = """a " struct Spurious {} " b""";
    let tail = """raw backslash \""";
    let book = Book { x: 2 };
}
'''
        self.assertEqual([d.name for d in check_config._decl_parse(sample, "goose")],
                         ["Book", "Record"])
        uses = check_config._decl_type_uses(sample, "goose")
        self.assertIn(("Book", 3, "type"), uses)
        self.assertIn(("Record", 3, "return"), uses)
        self.assertIn(("Book", 7, "struct-lit"), uses)

    def test_compound_annotations_stop_before_values(self):
        for lang, code in (
            ("typescript", "type Alias = (string | FirstType) &\n [number, SecondType];\n"
             "const value: number = mask | RuntimeValue; // | CommentType"),
            ("typescript", "let f: (arg: FirstType) => string |\n SecondType;"),
            ("python", "def f(x: FirstType) -> Callable[...,\n SecondType]: ..."),
            ("python", "def f(x: dict[str, tuple[int, FirstType]]) -> (\n str | SecondType):\n"
             "    return mask | RuntimeValue  # | CommentType"),
        ):
            with self.subTest(lang=lang):
                uses = check_config._decl_type_uses(code, lang)
                self.assertCountEqual([(name, line) for name, line, _ in uses],
                                      [("FirstType", 0), ("SecondType", 1)])

    def test_generic_arguments_include_later_and_nested_types(self):
        cases = (
            ("kotlin", "val value: Map<String, Pair<FirstType?,\n `SecondType`>>"),
            ("swift", "let value: Dictionary<String, Result<FirstType,\n SecondType>>"),
            ("rust", "let value: HashMap<String, Result<&'a FirstType,\n SecondType>>;"),
            ("typescript", "let value: Record<string, Map<FirstType,\n SecondType>>;"),
        )
        for lang, code in cases:
            with self.subTest(lang=lang):
                self.assertEqual(check_config._decl_type_uses(code, lang),
                                 [("FirstType", 0, "generic"), ("SecondType", 1, "generic")])

    def test_generic_parameters_exempt_only_the_declared_names(self):
        cases = (
            ("kotlin", "class Holder<out Element : MissingBound<String, NestedType>, Other>"
             "(val pair: Pair<Element, Other>)"),
            ("swift", "struct Holder<Element: MissingBound<String, NestedType>, Other> {"
             " let pair: Dictionary<Element, Other> }"),
            ("rust", "struct Holder<'a, Element: MissingBound<String, NestedType>, Other> {"
             " pair: HashMap<&'a Element, Other> }"),
            ("typescript", "type Holder<Element extends MissingBound<string, NestedType>, Other>"
             " = Map<Element, Other>"),
        )
        for lang, code in cases:
            with self.subTest(lang=lang):
                self.assertCountEqual([name for name, _, _ in check_config._decl_type_uses(code, lang)],
                                      ["MissingBound", "NestedType"])

    def test_generic_parameters_are_local_to_their_declarations(self):
        cases = (
            ("rust", "fn id<Absent>(a: Absent) -> Absent { a }\nfn other(x: Absent) {}"),
            ("typescript", "function id<Absent>(a: Absent): Absent { return a }\nfunction other(x: Absent) {}"),
            ("typescript", "interface Reader { read<Absent>(x: Absent): Absent;\nother(x: Absent): void }"),
            ("typescript", "const id = <Absent>(a: Absent) => a;\nlet x: Absent;"),
            ("kotlin", "class Holder<Absent>(val item: Absent)\nfun other(x: Absent) {}"),
            ("swift", "struct Holder<Absent> { let item: Absent }\nfunc other(x: Absent) {}"),
        )
        for lang, code in cases:
            with self.subTest(lang=lang, code=code):
                self.assertEqual(check_config._decl_type_uses(code, lang), [("Absent", 1, "type")])

    def test_typescript_generics_cover_heritage_and_object_return_types(self):
        code = """interface Box<Item> extends First<Item>, Second<Item> { get(): Item }
function wrap<Element>(value: Element): { item: Element } {
    const item: Element = value
    return { item }
}
let outside: Element
let other: Item"""
        self.assertEqual([(name, line) for name, line, _ in check_config._decl_type_uses(code, "typescript")
                          if name in ("Element", "Item")], [("Element", 5), ("Item", 6)])

    def test_typescript_method_parameters_and_call_arguments(self):
        code = """interface Reader {
    map<Element extends MissingBound>(x: Element): Element
}
const items = ready ? reader.map<string, MissingArgument>(value) : fallback;
const valid = a < Left && Right > b;"""
        self.assertCountEqual(check_config._decl_type_uses(code, "typescript"),
                              [("MissingBound", 1, "heritage"), ("MissingArgument", 3, "generic")])

    def test_swift_extension_sees_only_its_owners_type_parameters(self):
        code = """struct Holder<Element> {}
extension Holder { var item: Element? { nil } }
struct Other {}
extension Other { var item: Element? { nil } }"""
        self.assertEqual([use for use in check_config._decl_type_uses(code, "swift") if use[0] == "Element"],
                         [("Element", 3, "type")])

    def test_generic_calls_are_not_declarations_in_another_language(self):
        for lang in ("kotlin", "typescript"):
            with self.subTest(lang=lang):
                self.assertEqual(check_config._decl_type_uses("init<Good, MissingType>()", lang),
                                 [("Good", 0, "generic"), ("MissingType", 0, "generic")])
        code = "const id = <Element extends MissingBound>(x: Element): Element => x"
        self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("MissingBound", 0, "heritage")])

    def test_qualified_and_associated_types_keep_nested_arguments_visible(self):
        cases = (
            ("kotlin", "val a: Pair<String, pkg.Thing<MissingType>>", ["MissingType"]),
            ("swift", "let a: Result<Module.Thing<MissingType>, Error>", ["Module", "MissingType"]),
            ("rust", "let a: Iterator<Item = pkg::Thing<MissingType>>;", ["Iterator", "MissingType"]),
            ("typescript", "let a: Record<string, pkg.Thing<MissingType>>;", ["MissingType"]),
        )
        for lang, code, expected in cases:
            with self.subTest(lang=lang):
                names = [name for name, _, _ in check_config._decl_type_uses(code, lang)]
                self.assertEqual(names, expected)

    def assert_masked(self, lang, hidden):
        prefix, suffix = "Before() + ", " + RealType()"
        source = prefix + hidden + suffix
        expected = prefix + "".join("\n" if c == "\n" else " " for c in hidden) + suffix
        # Check the single pass and the two passes used by the declaration checker.
        self.assertEqual(scan(source, lang, mask_strings=True, strip_comments=True), expected)
        stripped = scan(source, lang, strip_comments=True)
        self.assertEqual(scan(stripped, lang, mask_strings=True), expected)

    def test_nested_comments(self):
        for lang in ("rust", "kotlin", "swift"):
            with self.subTest(lang=lang):
                self.assert_masked(lang, "/* outer /* inner */\n FakeType() */")

    def test_non_nesting_comments(self):
        for lang in ("typescript", "c"):
            with self.subTest(lang=lang):
                self.assert_masked(lang, "/* outer /* inner */")

    def test_interpolations(self):
        cases = [
            ("swift", r'"hi \( /* /* */ ) */ Foo("bar") ) tail"'),
            ("swift", r'##"hi \##( /* /* */ ) */ Foo(#"FakeType()"#) ) tail"##'),
            ("kotlin", '"hi ${Foo("FakeType() /*")} tail"'),
            ("kotlin", '"""hi ${Foo("""FakeType()""", "${nested("}")}") /* } */ } tail"""'),
            ("kotlin", '"hi ${run { /* outer /* inner */ } */ "FakeType()" } // }\n} tail"'),
            ("typescript", '`hi ${Foo("`", `nested ${"}"} FakeType()`) /* } */ } tail`'),
            ("typescript", '`hi ${{ value: "FakeType()" } // } `\n} tail`'),
            ("kotlin", r'"\${FakeType()}"'),
            ("typescript", r'`\${FakeType()}`'),
        ]
        for lang, source in cases:
            with self.subTest(lang=lang, source=source):
                self.assert_masked(lang, source)

    def test_swift_extended_regex_literals(self):
        # A backslash escapes the next character, an escaped closing delimiter included.
        for literal in ('#/Fake.x()/#', '##/Fake.x()/# still inside/##', '#/"/#',
                        r'#/\w+\#/#', r'#/a\#(\()/#', r'##/a\##/##',
                        r'#/a\/#Fake()/#', r'##/a\/##Fake()/##', r'##/a\/#Fake()/##', r'#/a\\/#'):
            with self.subTest(literal=literal):
                self.assert_masked("swift", literal)
                code = f"let r = {literal}\nlet y: Undeclared = z"
                self.assertEqual(check_config._decl_type_uses(code, "swift"), [("Undeclared", 1, "type")])
        # An escaped backslash leaves the closing delimiter after it unescaped.
        self.assertIn(("Fake", 0, "ctor"), check_config._decl_type_uses(r"let r = #/a\\/#Fake()", "swift"))

    def test_typescript_regex_literals(self):
        for regex in ('/"/g', "/'/", '/`/', r'/\/*/g', r'/[/*"`}\]]+\/x/gi'):
            with self.subTest(regex=regex):
                self.assert_masked("typescript", regex)
                self.assertEqual(scan(regex, "typescript", strip_comments=True), regex)

    def test_regex_in_template_interpolation(self):
        for template in (
            '`hi ${x.replace(/}/g, "`")} tail`',
            r'`${/["`}]/.test(value) ? `nested ${/\//}` : ""}`',
            '`${/* } ` */ /}/.test(x) // } `\n}`',
        ):
            with self.subTest(template=template):
                self.assert_masked("typescript", template)

    def test_typescript_regex_context(self):
        for prefix in ("", "return ", "case ", "throw ", "typeof ", "x => ", "if (ok()) ",
                       "if (ok) {} ", "function f() {}\n", "class C {}\n"):
            with self.subTest(prefix=prefix):
                self.assertEqual(scan(prefix + '/"/g', "typescript", mask_strings=True),
                                 prefix + "    ")
        for lhs in ("value", "2", "n++", "n--", "obj.return", "f(x)", "xs[0]", "({})",
                    "const v = {}", "const v = function() {}", "const v = class {}", '"x"'):
            with self.subTest(lhs=lhs):
                source = lhs + " / VisibleType.size / divisor"
                expected = ("   " if lhs == '"x"' else lhs) + " / VisibleType.size / divisor"
                self.assertEqual(scan(source, "typescript", mask_strings=True), expected)

    def test_check_19_sees_type_after_regex(self):
        for literal in ('/"/g', r'/\/*/g', '`hi ${x.replace(/}/g, "`")} tail`'):
            with self.subTest(literal=literal):
                code = f"const re = {literal};\nconst x: UndeclaredBogusType = 1;"
                self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                 [("UndeclaredBogusType", 1, "type")])

    def test_check_19_sees_type_after_statement_regex(self):
        reference = "const x: UndeclaredBogusType = 1;"
        for prefix in (
            "type Config = { a: number }",
            'import { a } from "./ok"',
            'import "./ok" /* line\nbreak */',
            'export * from "./ok"',
            "const a = 1; export { a }",
            "export function f<T>(): T extends { a: number } ? { b: number } : { c: number } { return {} as any; }",
            "const a = 1\n{ const b = 2 }",
            "loop: { break loop; }",
            "declare global { interface Window {} }",
            'declare module "foo" { export const x: number }',
            "declare function f(): { a: number }",
            "async function g(items: AsyncIterable<string>) { for await (const item of items)",
        ):
            with self.subTest(prefix=prefix):
                code = f'{prefix}\n/"/.test("s");\n{reference}'
                if prefix.startswith("async function"):
                    code += " }"
                self.assertIn(("UndeclaredBogusType", code.count("\n"), "type"),
                              check_config._decl_type_uses(code, "typescript"))

    def test_newline_division_after_expression(self):
        division = "\n / VisibleType.size / divisor"
        for prefix in (
            'import("./ok")', 'export default {}', 'const obj =\n{}',
            'type Alias = number\nconst size = value',
            'declare function f(): number\nconst size = value',
            'const type = value', 'const value = obj.for',
        ):
            with self.subTest(prefix=prefix):
                self.assertTrue(scan(prefix + division, "typescript", mask_strings=True).endswith(division))

    def assert_ts_division(self, prefix):
        division = "\n/ UndeclaredBogusType.size / 2"
        self.assertTrue(check_config._decl_clean(prefix + division, "typescript").endswith(division))
        # Check 19 counts static calls as type uses. Check the same operand in that position.
        code = prefix + division.replace(".size", ".size()")
        self.assertIn(("UndeclaredBogusType", prefix.count("\n") + 1, "receiver"),
                      check_config._decl_type_uses(code, "typescript"))

    def test_division_after_void_signatures(self):
        for declaration in ("type Handler = () => void", "declare function f(): void",
                            "declare function f(): number | void"):
            with self.subTest(declaration=declaration):
                self.assert_ts_division(declaration + "\nconst ratio = total")

    def test_parenthesized_return_types_inside_arrow_bodies(self):
        for result in ("number | string", "T & U", "typeof x", "keyof T", "readonly number[]", "a[0]",
                       "T extends U ? A : B", 'A["k"]', "A<B>", 'import("./x")', "new () => A", "void"):
            with self.subTest(result=result):
                prefix = f"const v = a < (() => {{ (x: number): ({result}) => x }}) > "
                for regex in ('/`/.test("x")', "/FakeRegexType.size()/.source"):
                    code = prefix + regex + ";\nconst x: UndeclaredBogusType = 1;"
                    uses = check_config._decl_type_uses(code, "typescript")
                    self.assertIn(("UndeclaredBogusType", 1, "type"), uses)
                    self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_valid_function_type_parameters_preserve_division(self):
        for parameters in ("this", "enum", "this: Context, arg?: Pair<A, B>, ...tail: T[]",
                           "{x}?: Point", "[x]: [T]", "...[x]: [T]", "callback: (x: T) => U"):
            with self.subTest(parameters=parameters):
                self.assert_ts_division(f"const v = fn<({parameters}) => void>")

    def test_object_and_tuple_return_types_are_not_parameter_patterns(self):
        results = (
            "{ readonly a: number }", "{ a?: number }", "{ a: number; b: string }",
            "{ [k: string]: number }", "{ (): void }", "{ new (): Foo }",
            "[a: number, b: string]", "[number, ...string[]]", "[number, string?]",
            "{ x: void }", "{ x: null }", "{ x: true }", "[void]", "[null]",
            "{ a: number | string }", "{ a: number[] }", "{ get a(): number }",
            "{ set a(v: number) }", "{ -readonly [K in keyof T]: T[K] }", "{ [K in keyof T]: number }",
            "{ [K in T[]]: number }", "{ [K in T extends U ? A : B]: number }",
            "{ [K in (keyof T)]: number }", "{ [K in ns.T[]]: number }", "{ [K in T[I][]]: number }",
        )
        for result in results:
            with self.subTest(result=result):
                prefix = f"const r = a < ((): ({result}) => 0) > "
                code = prefix + "/re/ / 1; const y = 1 as UndeclaredBogusType; const z = 1 / 2;"
                self.assertIn(("UndeclaredBogusType", 0, "cast"), check_config._decl_type_uses(code, "typescript"))
                uses = check_config._decl_type_uses(prefix + "/FakeRegexType.foo()/i;", "typescript")
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_binding_patterns_in_function_types_preserve_division(self):
        for pattern in (
            "{ x }", "{ x: alias, y }", "{ x: { y }, z: [w] }", "[, first, , second]",
            "[head, ...tail]", "{ x, ...rest }", '{ "display-name": label, 7: count, default: fallback }',
            "{ [key]: item }", "{ [flag ? left : right]: item }", "{ [obj?.key]: [first, { x: alias }] }",
            "{ x = init(), y: [z = 2] }", "[a = flag ? f() : g(), ...[b]]",
            "{ x: alias = fn<A, B>(), pattern = /re/ }", "{ [key ?? fallback]: value }",
            "{ [flag?.5:.3]: value }", "{ [f<A, B>()]: value }", "{ [`item${key}`]: value }",
            "{ [k in (obj[key])]: value }", "{ [k in ns.values[i]]: value }",
            "{ [k in (obj as T[])]: value }", "{ [k in ns.values as T[]]: value }",
            "{ [k in ((): number => 1)]: value }",
            "{ [k in left | right[index]]: value }", "{ [k in keyof(table)[index]]: value }",
            "{ [k in typeof (table[index])]: value }", "{ [k in typeof []]: value }",
            "{ [k in -values[index]]: value }", "{ [k in table[other[index]]]: value }",
            "{ [k in table[other as Key[]]]: value }", "{ [k in { a: value }]: value }",
            "{ [k in [first, second]]: value }",
            "{ [k in { m(): number { return 1; } }]: value }",
            "{ [k in { m<T>(x: T): T { return x; } }]: value }",
            "{ [k in keyof `a${({ m(): number })}`]: value }",
        ):
            with self.subTest(pattern=pattern):
                self.assert_ts_division(f"const r = makeFn<({pattern}) => void>")

    def test_mapped_type_operands_in_arrow_return_annotations(self):
        for operand in (
            "T | U[]", "T & U[]", "T | U extends X ? A : B", "T | keyof U",
            "T | keyof { a: number }", "T | readonly string[]", "T | (keyof U)[]", "T | infer U",
            "T | unique symbol", "{ a: number }[]", "[A, B][]", '"a"[]', "keyof (A)[]",
            "keyof (A | B) extends C ? D : E", "(T | U[])", "T[keyof U]", "T[U[]]",
            "T[U extends X ? A : B]", "string & keyof T", "(A) | (B[])", "typeof obj[]",
            "typeof obj.a[]", "typeof obj extends X ? A : B", "-1 | U[]", "-1 extends A ? B : C",
            "T | U[] as K", "T[U[keyof V]]", "T[U[V[]]]", "`key`[]", "`key${U}`[]", "42[]", "T[keyof (A)[]]",
            "void extends A ? B : C", "yield & U[]", "await.X[]",
        ):
            with self.subTest(operand=operand):
                code = (f"const r = a < ((): ({{ [K in {operand}]: number }}) => 0) > "
                        "/FakeRegexType.foo()/i / 1; const y = 1 as UndeclaredBogusType; const z = 1 / 2;")
                uses = check_config._decl_type_uses(code, "typescript")
                self.assertIn(("UndeclaredBogusType", 0, "cast"), uses)
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_rest_binding_trailing_comma(self):
        for kind, close in (("arr", "]"), ("obj", "}")):
            for end in (",", close):
                with self.subTest(kind=kind, end=end):
                    owner = check_config._DeclTsScope()
                    owner.param_head = "pattern"
                    scope = check_config._DeclTsScope()
                    scope.pattern_init(kind, owner)
                    scope.pattern_token("...", None, None)
                    scope.pattern_token("r", "rest", None)
                    scope.pattern_token(end, None, None)
                    self.assertEqual(owner.param_head, "pattern")

    def test_parenthesized_types_and_values_with_possible_bindings(self):
        for result in ("{ [k: string]: number }", "{ [f(k) + 1]: void }", "[number, string?]", "{ return }"):
            with self.subTest(result=result):
                self.assert_ts_division(f"const r = makeFn<({result})>")
        for expr in ("{ ...obj }", "[x = f()]", '{ x: alias = 1 }'):
            with self.subTest(expr=expr):
                code = f"const r = a < ({expr}) > /FakeRegexType.foo()/i;"
                self.assertNotIn("FakeRegexType", [name for name, _, _ in check_config._decl_type_uses(code, "typescript")])

    def test_slash_after_keyof_and_typeof_operands(self):
        for operand in ("keyof void", "keyof await", "keyof yield", "typeof await",
                        "typeof yield", "keyof typeof await"):
            with self.subTest(operand=operand):
                code = f"const r = x as {operand} / 1; const y = 1 as UndeclaredBogusType; const z = 1 / 2;"
                self.assertIn(("UndeclaredBogusType", 0, "cast"), check_config._decl_type_uses(code, "typescript"))
                code = (f"class C {{ k: {operand}\n"
                        "f(): void { lbl: { break lbl; } /FakeRegexType.foo()/i; } }")
                self.assertNotIn("FakeRegexType", [name for name, _, _ in check_config._decl_type_uses(code, "typescript")])

    def test_division_after_asserts_keyword_parameter(self):
        for name in ("await", "yield"):
            for gap in (" ", "\n"):
                with self.subTest(name=name, gap=gap):
                    code = (f"const r = fn as ({name}: any) => asserts {name}{gap}/ 1; "
                            "const y = 1 as UndeclaredBogusType; const z = 1 / 2;")
                    self.assertIn(("UndeclaredBogusType", code.count("\n"), "cast"),
                                  check_config._decl_type_uses(code, "typescript"))

    def test_predicate_return_types_preserve_slash_context(self):
        for subject in ("as", "satisfies"):
            with self.subTest(subject=subject):
                self.assert_ts_division(f"const r = makeFn<({subject}: any) => {subject} is T>")
        for keyword in ("void", "await", "yield"):
            for subject in ("a", "asserts a"):
                predicate = f"{subject} is {keyword}"
                for head in ("const v = getData() as (a: any) => ",
                             "type Fn = (a: any) => ", "declare function isOk(a: any): "):
                    with self.subTest(head=head, predicate=predicate):
                        prefix = head + predicate
                        if not head.startswith("const"):
                            prefix += "\nconst ratio = total\n"
                        code = prefix + " / 2; const sep = `/`;\nconst x: UndeclaredBogusType = 1;"
                        self.assertIn(("UndeclaredBogusType", code.count("\n"), "type"),
                                      check_config._decl_type_uses(code, "typescript"))
            with self.subTest(keyword=keyword):
                code = (f"class C {{ x: (a: any) => a is {keyword}\n"
                        "m(): void { lbl: { break lbl; } /FakeRegexType.size()/.source; } }")
                self.assertNotIn("FakeRegexType", [n for n, _, _ in check_config._decl_type_uses(code, "typescript")])
        for prefix in ("type T = is", "const x = value as is"):
            with self.subTest(prefix=prefix):
                code = prefix + "\nvoid /FakeRegexType.size()/.source;"
                self.assertNotIn("FakeRegexType", [n for n, _, _ in check_config._decl_type_uses(code, "typescript")])

    def test_class_field_initializer_after_bodyless_signature(self):
        for result in ("number", "void"):
            for expr in ("+{ a: 1 }", "1 + { a: 1 }", "!{ a: 1 }", "void { a: 1 }"):
                with self.subTest(result=result, expr=expr):
                    code = (f"abstract class C {{\nabstract m(): {result}\nx = {expr} / 2; y = `/`\n}}"
                            "\nconst x: UndeclaredBogusType = 1;")
                    self.assertIn(("UndeclaredBogusType", 4, "type"),
                                  check_config._decl_type_uses(code, "typescript"))
        for signature in ("m<T = { ok: boolean }>(x: T): T", "m(): <T = { ok: boolean }>(x: T) => T",
                          "m(x: unknown): x is { ok: boolean }"):
            with self.subTest(signature=signature):
                code = (f"class C {{ {signature} {{ lbl: {{ break lbl; }} /FakeRegexType.size()/.source; }} }}"
                        "\nconst x: UndeclaredBogusType = 1;")
                self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                 [("UndeclaredBogusType", 1, "type")])

    def test_division_after_object_signatures_and_jump_members(self):
        for declaration in OBJECT_SIGNATURES:
            for operand in ("total", "obj.debugger", "obj.break", "obj.continue", "jump"):
                with self.subTest(declaration=declaration, operand=operand):
                    self.assert_ts_division(f"{declaration}\nconst ratio = {operand}")
        self.assert_ts_division("class C { #break = 1; ratio() { return this.#break")

    def test_check_19_after_asi_declarations_and_jumps(self):
        for prefix in statement_regex_cases('/"/.test("s");'):
            with self.subTest(prefix=prefix):
                code = f"{prefix}\nconst x: UndeclaredBogusType = 1;"
                self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                 [("UndeclaredBogusType", code.count("\n"), "type")])

    def test_division_after_nonword_statement_starts(self):
        for expression in ("+x", "-x", "!x", "~x", "++x", "--x", "10", ".5", "[1][0]", "(x)",
                           '"hi".length', "'hi'.length", "`hi`.length", "`hi ${x}`.length"):
            with self.subTest(expression=expression):
                self.assert_ts_division("type A = number\n" + expression)

    def test_regex_after_module_attributes(self):
        for keyword in ("with", "assert"):
            for declaration in ('import data from "./ok.json"', 'import "./ok.css"',
                                'export { data } from "./ok.json"', 'export type { A } from "./ok.json"',
                                'export * from "./ok.json"'):
                with self.subTest(keyword=keyword, declaration=declaration):
                    code = (f'{declaration} {keyword} {{ type: "json" }}\n'
                            '/"/.test("s");\nconst x: UndeclaredBogusType = 1;')
                    self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                     [("UndeclaredBogusType", 2, "type")])

    def test_regex_after_ambient_module_or_namespace(self):
        for declaration in ('declare module "*.svg"', 'declare module "*.svg"\n{ export const x: string }',
                            "export as namespace Foo", "export as namespace\nFoo"):
            with self.subTest(declaration=declaration):
                code = declaration + '\n/"/.test("s");\nconst x: UndeclaredBogusType = 1;'
                self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                 [("UndeclaredBogusType", code.count("\n"), "type")])

    def test_regex_after_multiline_conditional_type(self):
        prefix = "type Choice<T> = T extends { a: number }\n  ? Record<string, T>\n  : T"
        self.assertEqual(scan(prefix + '\n/"/', "typescript", mask_strings=True), prefix + "\n   ")

    def test_generic_signature_continues_into_its_parameters(self):
        for prefix in ("type Fn = <T extends Record<string, number>>\n  (x: T) => T",
                       "declare function f<T extends Record<string, number>>\n  (x: T): void"):
            with self.subTest(prefix=prefix):
                self.assertEqual(scan(prefix + '\n/"/', "typescript", mask_strings=True), prefix + "\n   ")
        self.assert_ts_division("type Dict = Record<string, number>\n(value)")

    def test_static_receiver_across_comment(self):
        code = "VisibleType /* dotted call */\n .size()"
        self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("VisibleType", 0, "receiver")])

    def test_check_19_after_assertions_bindings_and_for_headers(self):
        for prefix in lexer_cases("import-prefix", "js-import-prefix"):
            with self.subTest(prefix=prefix):
                code = after_prefix(prefix, "const y: UndeclaredBogusType = 1")
                self.assertIn(("UndeclaredBogusType", code.count("\n"), "type"),
                              check_config._decl_type_uses(code, "typescript"))
                if "/ 2;" in prefix:
                    code = prefix.replace("/ 2;", "/ UndeclaredBogusType.size() / 2;")
                    line = code[:code.index("UndeclaredBogusType")].count("\n")
                    self.assertIn(("UndeclaredBogusType", line, "receiver"),
                                  check_config._decl_type_uses(code, "typescript"))

    def test_check_19_at_runtime_import_sites(self):
        for source in lexer_cases("ts-source"):
            with self.subTest(source=source):
                statement = 'import("../../../../backend/src")'
                self.assertIn(statement, source)
                code = source.replace(statement, "1 as UndeclaredBogusType")
                line = code[:code.index("UndeclaredBogusType")].count("\n")
                self.assertIn(("UndeclaredBogusType", line, "cast"), check_config._decl_type_uses(code, "typescript"))

    def test_check_19_hides_receivers_in_typescript_regexes(self):
        import_marker = r'import("..\/..\/..\/..\/backend\/src")'
        for source in lexer_cases("ts-local"):
            with self.subTest(source=source):
                self.assertIn(import_marker, source)
                code = source.replace(import_marker, "FakeRegexType.size()")
                uses = check_config._decl_type_uses(code, "typescript")
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_typescript_regex_masks_fake_declarations_only(self):
        marker = r'import("..\/..\/..\/..\/backend\/src")'
        for source in lexer_cases("ts-local"):
            with self.subTest(source=source):
                code = source.replace(marker, "const z: FakeRegexType = 1") + "\nconst y: RealType = 1;"
                uses = check_config._decl_type_uses(code, "typescript")
                self.assertIn(("RealType", code.count("\n"), "type"), uses)
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_regex_after_case_label_and_restricted_line_break(self):
        marker = r'import("..\/..\/..\/..\/backend\/src")'
        cases = list(lexer_cases("js-ts-local"))
        for declaration in ("async function f() {}", "class C {}"):
            cases.append("function* g() { yield\n" + declaration + " /" + marker + "/.source }")
        for source in cases:
            with self.subTest(source=source):
                code = source.replace(marker, "const z: FakeRegexType = 1")
                code += "\nconst y: RealType = 1;"
                uses = check_config._decl_type_uses(code, "typescript")
                self.assertIn(("RealType", code.count("\n"), "type"), uses)
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_regex_in_methods_and_static_initializers(self):
        for code in method_regex_cases():
            with self.subTest(code=code):
                uses = check_config._decl_type_uses(code, "typescript")
                self.assertIn(("RealType", 1, "type"), uses)
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_async_arrow_keeps_await_regex_operand(self):
        for head in ("async () =>", "async (n: number): Promise<number> =>"):
            with self.subTest(head=head):
                code = f"const f = {head} await /const z: FakeRegexType = 1/.source;\nconst y: RealType = 1;"
                uses = check_config._decl_type_uses(code, "typescript")
                self.assertIn(("RealType", 1, "type"), uses)
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])

    def test_numeric_literal_type_keeps_division_operands(self):
        for literal in ("1.5", "-1.5", "1e-5", "1e+5", "1.5e-2", ".25e+3",
                        "1_000.5_1e-1_2", "0xff_ffn", "0b1_0n", "0o7_7n"):
            for value in (f"makeFn<{literal}, string>", f"data as Box<{literal}>"):
                with self.subTest(value=value):
                    code = (f'const x = {value} / UndeclaredBogusType.size() / 2; '
                            'const sep = "/"; const y: UndeclaredBogusType = 1;')
                    uses = check_config._decl_type_uses(code, "typescript")
                    self.assertIn(("UndeclaredBogusType", 0, "receiver"), uses)
                    self.assertIn(("UndeclaredBogusType", 0, "type"), uses)

    def test_check_19_accepts_ecmascript_numeric_globals(self):
        stack = Path(check_config.__file__).resolve().parent.parent
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for rel in (check_config.REGISTRY_FILE, check_config.DECLARATIONS_ALLOW_FILE):
                (root / rel).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(stack / rel, root / rel)
            sample = root / "react-web/code-structures/typescript/globals.toml"
            sample.parent.mkdir(parents=True)
            sample.write_text('body = """\nlet x = Infinity; let y = NaN;\n"""\n', encoding="utf-8")
            findings, stats = check_config._decl_scan(check_config.Context(root, stack_root=root))
            self.assertEqual(findings, [])
            for name in ("Infinity", "NaN"):
                source = ("react-web", name, "typescript", "allow", "language.typescript.typescript-stdlib")
                self.assertEqual(stats["accepted"].get(source), 1)


class DeclarationVisibilityTests(unittest.TestCase):
    def test_native_type_uses_report_unresolved_declarations(self):
        for lang, code in (
            ("cpp", "using Alias = MissingType;"),
            ("cpp", "struct Item { std::optional<MissingType> value; };"),
            ("cpp", "struct Item { std::vector<std::optional<models::MissingType>> values; };"),
            ("cpp", "class Derived final : public detail::MissingType {};"),
            ("cpp", "struct Client { MissingType load() const; };"),
            ("cpp", "auto load() -> MissingType;"),
            ("cpp", "MissingType* load();"),
            ("cpp", "struct Client { const MissingType& load(); };"),
            ("goose", "type Alias = MissingType;"),
        ):
            with self.subTest(lang=lang, code=code):
                findings, _ = self.scan_targets(lang, lang + "-sdk", (), (code,), "", key="code")
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K1", "MissingType", 2)])

    def test_cpp_template_parameters_and_non_type_text(self):
        code = """#include <MissingHeader.h>
template<typename Value>
struct Wrapper {
    std::optional<Value> get() const;
    std::array<Value, MaxItems> values;
};
bool compare(int a, int b) { return a < MaxItems && b > 0; }
// using Comment = MissingType;
const char *text = "struct Fake : MissingBase {}";
"""
        findings, _ = self.scan_targets("cpp", "cpp-sdk", (), (code,), "", key="code")
        self.assertEqual(findings, [])
        for param in ("class", "typename"):
            source = code.replace("typename", param) + "Value outside;"
            findings, _ = self.scan_targets("cpp", "cpp-sdk", (), (source,), "", key="code")
            self.assertEqual([f["name"] for f in findings], ["Value"])

    def test_missing_type_in_compound_annotations_fails_k1(self):
        for lang, code in (
            ("typescript", "function read(value: string | MissingType): void {}"),
            ("typescript", "function read(x: 0 | MissingType): void {}"),
            ("typescript", "function read(x: [number?, MissingType?]): void {}"),
            ("typescript", "function read(x?: string | MissingType): void {}"),
            ("typescript", "type Read = { x? /* optional */ : string | MissingType };"),
            ("typescript", "interface Hooks { onLoad?(): MissingType; }"),
            ("typescript", "interface Hooks { onLoad?(): string | MissingType; }"),
            ("typescript", "interface Hooks<T extends { id: string; }> { onLoad?<ItemType>(x: ItemType): MissingType; }"),
            ("typescript", "type Box<T = string> = { fn?(): MissingType };"),
            ("typescript", "type Select<T> = T extends { id?: string } ? string : MissingType;"),
            ("typescript", "type Select<T> = T extends { id: string; } ? MissingType : string;"),
            ("typescript", "type Choose<T> = T extends <U>(x: U) => U ? MissingType : never;"),
            ("typescript", "type Choose<T> = T extends <U>(x: U) => U ? string : MissingType;"),
            ("typescript", "type Choose<T> = T extends (x: string) => string ? string : MissingType;"),
            ("typescript", "type Mapper = <T>(value: T) => MissingType;"),
            ("typescript", "function read(x: (<T>(y: T) => T) | MissingType): void {}"),
            ("typescript", "type Mapper = <Item extends { id: string }>(x: Item) => Item | MissingType;"),
            ("typescript", "type Mapper = (<MissingType>(x: MissingType) => MissingType) | MissingType;"),
            ("typescript", "type Choose<T> = T extends <MissingType>(x: MissingType) => MissingType "
             "? MissingType : never;"),
            ("typescript", "type Mapper = Array<<Item>(x: Item) => Item | MissingType>;"),
            ("typescript", "type Mapper = <Item extends MissingType>(x: Item) => Item;"),
            ("typescript", "type Choose<Input> = Input extends <Item>(x: Item) => {id: Item} "
             "? Input : MissingType;"),
            ("typescript", "type $Local = string; function read(x: $Local | MissingType): void {}"),
            ("typescript", "type Local$Id = string; function read(x: Local$Id | MissingType): void {}"),
            ("typescript", "function read(x: (new () => string) | MissingType): void {}"),
            ("typescript", "function read(x: (abstract new <T>() => T) | MissingType): void {}"),
            ("typescript", 'function read(x: import("mod").Value | MissingType): void {}'),
            ("typescript", 'type Read = import("mod").Nested.Value<string> & MissingType;'),
            ("typescript", "type Box<T = string> = { value: MissingType };"),
            ("typescript", "type Box<T = string> = { value: T | MissingType };"),
            ("typescript", "type Box<T = Array<Array<string>>> = { value: T | MissingType };"),
            ("typescript", "type Box<T> = T extends string ? number : MissingType;"),
            ("typescript", "type Box<T> = T extends string ? MissingType : number;"),
            ("typescript", "type Options = { bits: number | MissingType };"),
            ("typescript", "function read(x: [{ bits: -1.5 | MissingType }]): void {}"),
            ("python", "def read(value: str | MissingType):\n    pass"),
            ("python", "class _Local:\n    pass\n\ndef read(x: _Local | MissingType):\n    pass"),
            ("python", "def read() -> dict[str, MissingType]:\n    pass"),
            ("python", "def read(x:\n    str | MissingType):\n    pass"),
            ("python", "def read() -> tuple[Literal[0], MissingType]:\n    pass"),
            ("python", "def read(x: tuple[*tuple[int, ...], MissingType]) -> None:\n    pass"),
        ):
            with self.subTest(code=code):
                findings, _ = self.scan_targets(lang, "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType")])

    def test_typescript_arrow_bindings_cover_expressions_and_return_operands(self):
        for body in ("x ?? (y as Item)", "x ? x : (y as Item)", "(x ? x : (y as Item))",
                     "x?.value ?? (y as Item)", "x > 0 ? x : (y as Item)"):
            with self.subTest(body=body):
                code = f"const pick = <Item>(x: Item | null, y: Item) => {body};"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        for suffix in ("", "[]", "['data']", "[] [number]['data']"):
            with self.subTest(suffix=suffix):
                code = "type Mapper = <Item>(x: Item) => { data: Item }" + suffix + " | Item;"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        for code in (
            "const pick = <Item>(x: Item) => x ?? (x as Item); let outside: Item;",
            "type Mapper = <Item>(x: Item) => { data: Item }[] | Item; let outside: Item;",
            "type Choose<T> = T extends <Item>(x: Item) => { data: Item }[] ? Item : never;",
            "type Choose<T> = T extends <Item>(x: Item) => Item ? never : Item;",
        ):
            with self.subTest(code=code):
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Item")])

    def test_typescript_arrow_expression_boundaries(self):
        for body in ("flag ? { data: x } : (x as Item)", "flag ? ({ data: x }) : (x as Item)",
                     "[x].map((a: Item) => a)", "[x]\n    .map((a: Item) => a)",
                     "[x][0] as Item", "[x]\n    [0] as Item", "x\n    + (x as Item)",
                     "x\n - (x as Item)", "x\n * (x as Item)", "x\n / (x as Item)",
                     "x\n && (x as Item)", "x\n || (x as Item)", "x\n ?? (x as Item)",
                     "flag\n ? x\n : (x as Item)",
                     "[x]\n    ?.map((a: Item) => a)", "{ return x as Item; }"):
            with self.subTest(body=body):
                params = "x: Item, flag: boolean" if "flag" in body else "x: Item"
                code = f"const pick = <Item>({params}) =>\n    {body}\nlet outside: Item;"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K1", "Item", 2 + code.count("\n"))])

    def test_typescript_arrow_binary_continuations_keep_type_parameters_local(self):
        for operator in ("==", "===", "!=", "!==", ">", ">=", "<", "<=", "+", "-", "*", "**",
                         "/", "%", "&&", "||", "??", "&", "|", "^", "<<", ">>", ">>>", "in", "instanceof"):
            for separator in (" ", "\n    "):
                with self.subTest(operator=operator, separator=separator):
                    code = (f"const compare = <Item>(x: Item) => x{separator}{operator} (x as Item);\n"
                            "let outside: Item;")
                    self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                     [("Item", code.count("\n"), "type")])
        for statement in ("!flag", "++count", "--count"):
            code = f"const pick = <Item>(x: Item) => x\n{statement} as Item;"
            self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("Item", 1, "cast")])

    def test_typescript_private_generic_calls_are_not_declarations(self):
        for name in ("function", "class", "other"):
            with self.subTest(name=name):
                code = (f"class Example {{ #{name}<T>() {{}}\n"
                        f"run() {{ this.#{name}<MissingType>(); }} }}")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType")])

    def test_typescript_function_return_arrows_end_at_the_body(self):
        for code in (
            "function wrap<Item>(x: Item): () => Item { return () => x; } let outside: Item;",
            "class Foo { bar<Item>(x: Item): () => Item { return () => x; } baz(y: Item) {} }",
            "function wrap<Item>(x: Item): () => { item: Item } { return () => ({item:x}); } let y: Item;",
        ):
            with self.subTest(code=code):
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Item")])

    def test_typescript_statement_blocks_keep_generic_calls(self):
        for block in ("case 1: BODY", "default: BODY", "switch (x) { case 1: BODY }", "switch (x) { default: BODY }",
                      "switch (x) { case a ? b : c: BODY }", "outer: BODY", "if (x) BODY"):
            with self.subTest(block=block):
                code = block.replace("BODY", "{ MissingCall<MissingArg>(); }")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", "MissingCall"), ("K1", "MissingArg")])
        code = "const obj = { nested: { Run<Item>(x: Item) {} } };"
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(findings, [])

    def test_typescript_keyword_properties_do_not_bind_type_arguments(self):
        for name in ("class", "other", "default", "interface"):
            for access in (".", "?.", ". /* note */ "):
                with self.subTest(name=name, access=access):
                    code = f"const obj = {{ {name}<T>() {{}} }}; obj{access}{name}<MissingType>();"
                    findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType")])

    def test_typescript_initializer_calls_do_not_declare_methods(self):
        for prefix in ("1 + ", "1 +\n", "1 -\n", "1 *\n", "1 /\n", "1 %\n", "1 &\n", "1 |\n",
                       "1 ^\n", "1 ??\n", "1 &&\n", "1 ||\n", "flag ?\n", "flag ? x :\n",
                       "1,\n", "\n", "1 **\n", "1 <<\n", "1 >\n", "1 >>\n", "x +\n\n",
                       "!", "void", "!\n", "~\n", "void\n", "typeof\n", "delete\n",
                       "await\n", "yield\n", "new\n"):
            with self.subTest(prefix=prefix):
                suffix = " : fallback" if prefix == "flag ?\n" else ""
                code = ("interface Reader { read(): void; }\n"
                        f"class Foo {{ value = {prefix} MissingCall<MissingArg>(){suffix}; }}\n"
                        f"class Bad implements Reader {{ value = {prefix} read(){suffix}; }}")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", "MissingCall"), ("K1", "MissingArg"), ("K2", "read")])
        code = ("interface Reader { open(): void\n read(): void }\n"
                "class Bad implements Reader { value = count++\n open() {} }\n"
                "class Good implements Reader { value: Array<string>\n open() {}\n read() {} }")
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "read")])

    def test_typescript_literal_initializers_end_before_methods(self):
        for value in ("'abc'", "'abc';", '"abc"', "`abc`", "'' /* comment */", "'abc' +\n 'def'",
                      "/abc/", "/abc/g", "/abc/;", "/MissingType.Make()/gi /* comment */"):
            with self.subTest(value=value):
                code = ("interface Reader { read(): void; }\n"
                        f"class Good implements Reader {{ label = {value}\n read() {{}} }}")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])

    def test_typescript_anonymous_class_heritage(self):
        declarations = "class Base {} interface Reader { read(): void; }"
        for head in ("class Named", "export default class", "const obj = class",
                     "export default class extends Base", "const obj = class extends Base"):
            with self.subTest(head=head):
                code = f"{head} implements MissingType {{}}"
                findings, _ = self.scan_targets("typescript", "source", (), (declarations, code), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType")])
                code = f"{head} implements Reader {{}}"
                findings, _ = self.scan_targets("typescript", "source", (), (declarations, code), "")
                self.assertEqual([f["kind"] for f in findings], ["K2"])
        classes = ("const first = class implements Reader { read() {} };\n"
                   "const second = class implements Reader {};")
        findings, _ = self.scan_targets("typescript", "source", (), (declarations, classes, classes), "")
        self.assertEqual([f["kind"] for f in findings], ["K2", "K2"])
        code = "interface Box<T> { get(): T } export default class<Item> implements Box<Item> { get(): Item {} }"
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(findings, [])

    def test_typescript_object_method_names_are_not_calls(self):
        for name in ("Handle", "handle", "Read", "read"):
            with self.subTest(name=name):
                signature = f"{name}<Item>(x: Item): Item"
                code = (f"interface Reader {{ {signature}; }}\n"
                        f"type Handler = {{ {signature}; }};\n"
                        f"const obj = {{ {signature} {{ return x; }} }};")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        code = "const obj = { value: Make<MissingArg>(),\n Run<Item>(x: Item) { Make<Item>(); } };"
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                              [("K1", "Make"), ("K1", "MissingArg"), ("K1", "Make")])

    def test_typescript_generic_method_names_are_not_calls(self):
        for name in ("Read", "$Read", "read"):
            with self.subTest(name=name):
                code = (f"interface Reader {{ {name}<Thing>(a: Thing): Thing; }}\n"
                        f"class Good implements Reader {{ {name}<Item>(a: Item): Item {{ return a; }} }}")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        code = """class Example {
    value =
        MissingCall<MissingValue>();
    other = ready ?
        Make<MissingArgument>() : fallback;
    Read<Item>(x: Item): Item { Read<string>(); return x; }
    $Read<Item>(x: Item) { return $Read<Item>(x); }
}"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        missing = ("Read", "$Read", "MissingCall", "MissingValue", "Make", "MissingArgument")
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings], [("K1", name) for name in missing])

    def test_typescript_imports_resolve_aliased_interfaces(self):
        reader = "export interface Reader { read(): void; }"
        for clause, name in (("{ Reader }", "Reader"), ("type { Reader as Local$Reader }", "Local$Reader"),
                             ("Local, { type Reader as $Alias }", "$Alias")):
            with self.subTest(clause=clause):
                code = (f"import {clause} from './reader';\n"
                        f"class Bad implements {name} {{}}\n"
                        f"class Good implements {name} {{ read() {{}} }}\n"
                        f"interface Child extends {name} {{}}\nclass Indirect implements Child {{}}")
                findings, _ = self.scan_targets("typescript", "source", (), (reader, "class Local {}", code), "")
                self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                      [("K2", "Bad conforms to Reader"), ("K2", "Indirect conforms to Reader")])

    def test_typescript_imports_validate_each_binding(self):
        for clause, missing in (
            ("{ MissingType }", ["MissingType"]),
            ("{MissingType}", ["MissingType"]),
            ("/* note */ {MissingType}", ["MissingType"]),
            ("{MissingType} /* note */", ["MissingType"]),
            ("/* note */ { MissingType }", ["MissingType"]),
            ("Local, /* note */ {MissingType} // note\n", ["MissingType"]),
            ("type {MissingType}", ["MissingType"]),
            ("Local, { MissingType }", ["MissingType"]),
            ("Local, {MissingType}", ["MissingType"]),
            ("Local, {MissingType, MissingOther}", ["MissingType", "MissingOther"]),
            ("MissingDefault, { Reader }", ["MissingDefault"]),
            ("MissingDefault, { Reader,\n type MissingType as Local$Name, OtherType, }",
             ["MissingDefault", "MissingType", "OtherType"]),
            ("Local, { Reader }", []),
            ("Local, * as Namespace", []),
        ):
            with self.subTest(clause=clause):
                code = f"import {clause} from './reader';"
                if "Namespace" in clause:
                    code += "\nNamespace.make<Array<string>>();"
                findings, stats = self.scan_targets("typescript", "source", (),
                                                    ("class Local {} interface Reader {}", code), "")
                self.assertEqual(stats["placeholders"], 0)
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", name) for name in missing])

    def test_typescript_single_line_import_keeps_only_real_placeholders(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "example.toml"
            path.write_text("""declaration = "import {MissingType} from './{module}';"\n""", encoding="utf-8")
            snippet, = check_config._decl_snippets(path, path.name, "source", ["typescript"])
            self.assertEqual(snippet.placeholders, 1)
            self.assertEqual(snippet.text, "import {MissingType} from './Placeholder';")
            self.assertEqual(check_config._decl_type_uses(snippet.text, "typescript"),
                             [("MissingType", 0, "import")])

    def test_typescript_commented_import_preserves_offsets_inside_fences(self):
        text = ("```ts\nimport /* before\n */ {MissingType} /* after */ from './{module}';\n"
                "// import {example} from './unused';\n```")
        normalized, count = check_config._decl_normalize_placeholders(text)
        self.assertEqual(count, 2)
        self.assertEqual(normalized, text.replace("{module}", "Placeholder").replace("{example}", "Placeholder"))

    def test_fenced_imports_are_independent_of_markdown_prose(self):
        for prose in ("Here is a sample:", "Here's a sample:", "/* unfinished"):
            with self.subTest(prose=prose):
                code = f"{prose}\n\n```ts\nimport {{MissingType}} from './reader';\n```"
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "", key="description")
                self.assertEqual(stats["placeholders"], 0)
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K1", "MissingType", 5)])
        text = ("{title}\n```ts\nimport {FirstType} from './{path}'; /*\n```\nHere's another:\n"
                "~~~ts\nimport /* note */ {SecondType} from './lib';\n~~~")
        normalized, count = check_config._decl_normalize_placeholders(text)
        self.assertEqual(count, 2)
        self.assertEqual(normalized, text.replace("{title}", "Placeholder").replace("{path}", "Placeholder"))

    def test_markdown_fences_match_the_whole_opening_run(self):
        for char, other in (("`", "~"), ("~", "`")):
            for size in (3, 4, 6):
                with self.subTest(char=char, size=size):
                    fence = char * size
                    text = (f"Here's a sample\n{fence} ts\nimport {{MissingType}} from './lib';\n"
                            f"{fence}  \nimport {{Outside}} from './lib';")
                    findings, _ = self.scan_targets("typescript", "source", (), (text,), "", key="description")
                    self.assertEqual([(f["name"], f["line"]) for f in findings], [("MissingType", 4)])
                    for invalid in (other * size, fence[:-1], fence + " text"):
                        body = f"{fence}ts\nfirst\n{invalid}\nsecond\n"
                        self.assertIsNone(check_config._DECL_FENCE.match(body))
                        match = check_config._DECL_FENCE.match(body + fence + char)
                        self.assertEqual(match["code"], f"first\n{invalid}\nsecond\n")

    def test_toml_fences_use_decoded_strings_and_physical_lines(self):
        sample = "~~~ts\nimport {MissingType} from './thing';\n~~~"
        escaped = sample.replace("\n", r"\n")
        unicode_escaped = sample.replace("\n", r"\u000A")
        for key in ("description", '"description"', "'description'"):
            for raw, line in ((f'"""\n{sample}\n"""', 3), (f"'''\n{sample}\n'''", 3),
                              (f'"{escaped}"', 1), (f'"""\n{escaped}"""', 2),
                              (f'"""Start\\n{sample}"""', 2),
                              (f'"{unicode_escaped}"', 1)):
                with self.subTest(key=key, raw=raw):
                    content = (f"{key} = {raw}\n"
                               f"literal = '''{escaped}'''\n"
                               'notes = "MissingType.make() is prose"\n'
                               'wrong = "~~~ts\\nMissingType()\\n~~~"\n')
                    findings, stats = self.scan_targets("typescript", "source", (), (content,), "", key=None)
                    self.assertEqual(stats["scanned"], 1)
                    self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                     [("K1", "MissingType", line)])

    def test_toml_fences_map_each_decoded_line_to_its_source(self):
        content = r'''"description" = """
Prose\n~~~ts\nclass Known {}\nKnown();\nFirstMissing();
Known();\nSecondMissing();
~~~"""
'''
        findings, _ = self.scan_targets("typescript", "source", (), (content,), "", key=None)
        self.assertEqual([(f["name"], f["line"]) for f in findings],
                         [("FirstMissing", 2), ("SecondMissing", 3)])

    def test_folded_toml_receivers_keep_their_physical_lines(self):
        content = r'''code = """
FirstMissing.make(); \
    SecondMissing.make()
"""'''
        for lang in ("typescript", "python", "swift", "kotlin"):
            with self.subTest(lang=lang):
                findings, _ = self.scan_targets(lang, "source", (), (content,), "", key=None)
                self.assertEqual([(f["name"], f["line"]) for f in findings],
                                 [("FirstMissing", 2), ("SecondMissing", 3)])

    def test_adjacent_python_annotation_literals_keep_their_own_lines(self):
        code = 'é: ("tuple[FirstMissing, "\n    "SecondMissing]")'
        findings, _ = self.scan_targets("python", "source", (), (code,), "")
        self.assertEqual([(f["name"], f["line"]) for f in findings],
                         [("FirstMissing", 2), ("SecondMissing", 3)])

    def test_quoted_python_types_keep_physical_lines_across_folds_and_newlines(self):
        folded = r'''code = """
é: "tuple[FirstMissing, \
    SecondMissing]"
"""'''
        multiline = ("code = '''\n"
                     'field: """tuple[FirstMissing,\n    SecondMissing]"""\n'
                     "'''")
        for content in (folded, multiline):
            with self.subTest(content=content):
                findings, _ = self.scan_targets("python", "source", (), (content,), "", key=None)
                self.assertEqual([(f["name"], f["line"]) for f in findings],
                                 [("FirstMissing", 2), ("SecondMissing", 3)])

    def test_folded_toml_fence_handles_escapes_placeholders_and_repeated_names(self):
        content = r'''description = """
~~~python\r\nprint('é {placeholder_before_fold}'); MissingType.make(); \
    MissingType.make(); print('{placeholder_across_a_long_\
    fold}'); ThirdMissing.make(); \

    Fourth\u004Dissing.make()\n~~~"""
'''
        findings, _ = self.scan_targets("python", "source", (), (content,), "", key=None)
        self.assertEqual([(f["name"], f["line"]) for f in findings],
                         [("MissingType", 2), ("MissingType", 3), ("ThirdMissing", 4), ("FourthMissing", 6)])

    def test_toml_nested_strings_retain_keys_and_physical_lines(self):
        literal = r'''"~~~ts\nimport {MissingType} from './thing';\n~~~"'''
        keys = ("section.description", "section . description", '"section".description',
                'section."description"', '"section"."description"', r'section."des\u0063ription"')
        cases = [(f"{key} = {literal}", 1) for key in keys]
        cases.extend(((f"notes = [\n  # ignored\n  {literal},\n]", 3),
                      (f"notes = [{{sample = [{literal}]}}]", 1),
                      (f'[[notes]]\nbody = "prose"\n[[notes]]\ntext = {literal}', 4)))
        for content, line in cases:
            with self.subTest(content=content):
                content += f"\n[wrong]\nnotes = [{literal}]\n"
                findings, stats = self.scan_targets("typescript", "source", (), (content,), "", key=None)
                self.assertEqual(stats["scanned"], 1)
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K1", "MissingType", line)])

    def test_toml_code_decodes_escapes_and_ignores_header_text(self):
        for header in ("wrong", "ok"):
            for quotes in ('"', '"""'):
                content = (f'description = """\n[{header}]\n"""\n'
                           f'code = {quotes}// comment\\nMissingType.make();{quotes}\n'
                           '[wrong]\ncode = "IgnoredType.make();"\n')
                with self.subTest(header=header, quotes=quotes):
                    findings, _ = self.scan_targets("typescript", "source", (), (content,), "", key=None)
                    self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                     [("K1", "MissingType", 4)])

    def test_toml_code_fields_depend_on_decoded_content(self):
        for quotes in ('"', "'", '"""', "'''"):
            for key in ("code", "body", "template", "full_file", "sample", "example"):
                with self.subTest(key=key, quotes=quotes):
                    literal = "'" if quotes.startswith('"') else '"'
                    values = ("let item: MissingType;", f"import MissingImport from {literal}./lib{literal}",
                              "MissingReceiver.make()", "class Known {} let valid: Known;")
                    content = "\n".join(f"item{i}.{key} = {quotes}{value}{quotes}"
                                        for i, value in enumerate(values))
                    content += f"\n[examples]\nnotes = {quotes}IgnoredType.make(){quotes}\n"
                    findings, stats = self.scan_targets("typescript", "source", (), (content,), "", key=None)
                    self.assertEqual(stats["scanned"], 4)
                    self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                     [("K1", "MissingType", 1), ("K1", "MissingImport", 2),
                                      ("K1", "MissingReceiver", 3)])

    def test_toml_fences_normalize_escaped_line_breaks(self):
        for newline in (r"\n", r"\r\n", r"\u000D\u000A"):
            content = ('description = """\n' + newline.join(("~~~ts", "class Known {}", "Known();",
                                                            "\\\n  MissingType.make();", "~~~", "")) + '"""')
            with self.subTest(newline=newline):
                findings, _ = self.scan_targets("typescript", "source", (), (content,), "", key=None)
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K1", "MissingType", 3)])

    def test_typescript_lexical_namespace_survives_anonymous_classes(self):
        for head in ("const Bad = class", "class Bad"):
            for base in ("Reader", "Lib.Reader"):
                with self.subTest(head=head, base=base):
                    code = ("namespace Lib { interface Reader { read(): void; }\n"
                            f"{head} implements {base} {{}};\n"
                            "const Good = class implements Reader { read() {} }; }")
                    for prefix in ("", "interface Reader { other(): void; }\n"):
                        findings, _ = self.scan_targets("typescript", "source", (), (prefix + code,), "")
                        self.assertEqual([f["kind"] for f in findings], ["K2"])
                        self.assertTrue(findings[0]["context"].endswith(" conforms to Lib.Reader"))

    def test_typescript_named_namespace_imports_keep_qualified_members(self):
        library = "export namespace Lib { export interface Reader { read(): void; } }"
        for clause, root in (("{ Lib }", "Lib"), ("{ Lib as Other }", "Other"),
                             ("type { Lib as Renamed }", "Renamed")):
            with self.subTest(clause=clause):
                code = (f"import {clause} from './lib';\n"
                        f"class Bad implements {root}.Reader {{}}\n"
                        f"type Alias = {root}.Reader; class Indirect implements Alias {{}}\n"
                        f"class Good implements {root}.Reader {{ read() {{}} }}\n"
                        f"class Unknown implements {root}.MissingType {{}}\n"
                        f"let missing: Array<{root}.MissingType>;")
                findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings], [
                    ("K2", "Bad", "Bad conforms to Lib.Reader"),
                    ("K2", "Indirect", "Indirect conforms to Lib.Reader"),
                    ("K1", "Lib.MissingType", "heritage"), ("K1", "Lib.MissingType", "generic"),
                ])

    def test_typescript_imported_roots_survive_lexical_collisions(self):
        library = "export namespace Lib { export interface Reader { read(): void; } }"
        code = """import { Lib as Other } from './lib';
namespace Local {
    export namespace Lib { export interface Reader { other(): void; } export class OnlyLocal {} }
    type Alias = Other.Reader;
    interface Child extends Alias {}
    class Bad implements Other.Reader { other() {} }
    class Indirect implements Child {}
    class Good implements Other.Reader { read() {} }
    class LocalGood implements Lib.Reader { other() {} }
    let wrong: Other.OnlyLocal;
    let right: Lib.OnlyLocal;
}"""
        findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings], [
            ("K2", "read", "Local.Bad conforms to Lib.Reader"),
            ("K2", "Local.Indirect", "Local.Indirect conforms to Lib.Reader"),
            ("K1", "Lib.OnlyLocal", "type"),
        ])

    def test_typescript_inner_namespace_shadows_only_the_local_import_spelling(self):
        library = "export namespace Lib { export interface Reader { read(): void; } }"
        code = """import { Lib as Other } from './lib';
namespace Local {
    export namespace Other { export interface Reader { other(): void; } export class Known {} }
    type Alias = Other.Reader;
    class Bad implements Other.Reader { read() {} }
    class Good implements Alias { other() {} }
    let value: Other.Known;
    new (Other.Missing)();
}
class Outside implements Other.Reader { read() {} }"""
        findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings], [
            ("K2", "other", "Local.Bad conforms to Local.Other.Reader"),
            ("K1", "Local.Other.Missing", "ctor"),
        ])

    def test_typescript_namespace_value_exports_and_expression_names(self):
        code = """namespace Lib {
    function secret() {}
    const hidden = 42;
    export function open() {}
    export const build = function make() {};
    export let ready = true, next = function internal() {};
    export namespace More { export const visible = 1; }
    namespace Private { export const value = 1; }
}"""
        for member in ("secret", "hidden", "make", "internal", "Private.value"):
            with self.subTest(member=member):
                queries = ("type Good = typeof Lib.open | typeof Lib.build | typeof Lib.next | typeof Lib.More.visible;"
                           f" type Bad = typeof Lib.{member};")
                findings, _ = self.scan_targets("typescript", "source", (), (code, queries), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Lib." + member)])

    def test_typescript_static_and_object_paths_survive_namespace_merges(self):
        library = """export class Models { static make() {} static count = 1; instance() {} }
export namespace Lib {
    export const first = 1, second = 2,
        options = { version: 1, nested: { name: 'v' } };
    export class Factory { static create() {} private static hidden() {} }
}"""
        code = """import { Models, Lib } from './lib';
interface Spec { make(): void; }
class Bad extends Models implements Spec { other() {} }
type Valid = typeof Models.make | typeof Models.count | typeof Lib.first | typeof Lib.second
    | typeof Lib.Factory.create | typeof Lib.options.version | typeof Lib.options.nested.name;
type Invalid = typeof Models.instance | typeof Lib.Factory.hidden | typeof Lib.options.unknown
    | typeof Lib.options.nested.wrong;"""
        namespace = "export namespace Models { export interface Shape {} }"
        for declarations in ((library,), (library, namespace), (namespace, library)):
            with self.subTest(declarations=declarations):
                findings, _ = self.scan_targets("typescript", "sdk", ("app",), declarations, code)
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings], [
                    ("K2", "make"), ("K1", "Models.instance"), ("K1", "Lib.Factory.hidden"),
                    ("K1", "Lib.options.unknown"), ("K1", "Lib.options.nested.wrong")])

    def test_typescript_quoted_enum_keys_only_at_member_heads(self):
        code = """enum Color { /* note */ "Red", 'Green' = "Other", Blue, "Deep" = 3 }
type Shade = Color.Red | Color.Green | Color.Blue | typeof Color.Deep;
type Unknown = Color.Other | typeof Color.Missing;"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                              [("K1", "Color.Other"), ("K1", "Color.Missing")])

    def test_typescript_value_queries_and_enum_member_types(self):
        library = """export namespace Lib {
    export function make() { const privateValue = 1; }
    export const version = 1;
    export var count = 2;
    export let ready = true;
    export class Known {}
    export interface Shape {}
    export enum Color { Red, Blue = 2, Green = 3 }
}"""
        code = """import { Lib as Api } from './lib';
type Make = typeof Api.make;
type Version = typeof Api.version;
type Counts = Array<typeof Api.count>;
let ready: typeof Api.ready;
let ctor: typeof Api.Known;
let color: Api.Color.Red | Api.Color.Blue;
type Colors = Array<Api.Color.Green>;
type BadValue = typeof Api.absent;
type LocalValue = typeof Api.privateValue;
type BadQuery = typeof Api.Shape;
type BadType = Api.make;
type BadColor = Api.Color.Missing;
let unqualified: Red;"""
        findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings], [
            ("K1", name) for name in ("Lib.absent", "Lib.privateValue", "Lib.Shape", "Lib.make",
                                     "Lib.Color.Missing", "Red")])

    def test_typescript_merged_namespaces_keep_members_in_either_order(self):
        ns = "export namespace Models { export interface Known {} }"
        code = "import { Models } from './lib'; let x: Models.MissingType; let y: Models.Known;"
        for primary in ("class Models {}", "interface Models {}", "enum Models { Red }", "function Models() {}"):
            for pair in ((ns, primary), (primary, ns)):
                with self.subTest(pair=pair):
                    findings, _ = self.scan_targets("typescript", "sdk", ("app",), pair, code)
                    self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Models.MissingType")])

    def test_typescript_qualified_constructors_check_the_entire_path(self):
        library = ("namespace Lib { export class Known {} "
                   "export namespace Inner { export class Known {} } } class MissingType {}")
        for gap in ("", " /* gap */ ", "\n "):
            for root in ("Lib", "Lib.Inner"):
                with self.subTest(gap=gap, root=root):
                    code = f"new {root}.{gap}Known(); new {root}.{gap}MissingType<string>();"
                    findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", root + ".MissingType", "ctor")])

    def test_typescript_grouped_constructor_operands(self):
        library = "export namespace Lib { export class Known {} } class MissingType {}"
        for head, tail in (("(", ")()"), ("((", "))"), (" ( /* gap */ ", " )")):
            with self.subTest(head=head, tail=tail):
                code = (f"import {{ Lib as Api }} from './lib'; new{head}Api.Known{tail};"
                        f"new{head}Api.MissingType{tail};")
                findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Lib.MissingType", "ctor")])

    def test_typescript_namespace_type_positions_require_the_member(self):
        library = "namespace Lib { export interface Known { name: string; } } interface MissingType {}"
        for position in ("let x: Lib.{};", "type Alias = Lib.{}; class Bad implements Alias {{ name = 'x'; }}",
                         "let x: Array<Lib.{}>;", "consume<Lib. /* member */ {}>();",
                         "class Bad implements Lib.{} {{ name = 'x'; }}"):
            for member in ("MissingType", "Known"):
                with self.subTest(position=position, member=member):
                    code = library + "\n" + position.format(member)
                    findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                    expected = [] if member == "Known" else [("K1", "Lib.MissingType")]
                    self.assertEqual([(f["kind"], f["name"]) for f in findings], expected)

    def test_typescript_namespace_heritage_resolves_the_interface(self):
        reader = "export interface Reader { read(): void; }"
        unrelated = "interface Lib { other(): void; }"
        for clause in ("type * as Lib", "* as Lib"):
            with self.subTest(clause=clause):
                code = (f"import {clause} from './reader';\n"
                        "class Bad implements Lib.Reader {}\n"
                        "class Good implements Lib.Reader { read() {} }\n"
                        "interface Child extends Lib.Reader {}\nclass Indirect implements Child {}")
                for declarations in ((reader,), (reader, unrelated)):
                    findings, _ = self.scan_targets("typescript", "source", (), (*declarations, code), "")
                    self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                          [("K2", "Bad conforms to Reader"), ("K2", "Indirect conforms to Reader")])

    def test_typescript_qualified_heritage_preserves_namespace_identity(self):
        global_reader = "interface Reader { wrong(): void; }"
        namespace = """namespace Lib {
    export interface Reader { read(): void; }
    export interface Child extends Reader {}
}"""
        code = """class Good implements Lib.Reader { read() {} }
class Global implements Reader { wrong() {} }
class Bad implements Lib.Reader { wrong() {} }
class Indirect implements Lib.Child {}
class Unknown implements Lib.MissingType {}
class Unqualified implements MissingType {}"""
        for snippets in ((global_reader + "\n" + namespace + "\n" + code,), (namespace, global_reader, code)):
            with self.subTest(snippets=snippets):
                findings, _ = self.scan_targets("typescript", "source", (), snippets, "")
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings], [
                    ("K2", "read", "Bad conforms to Lib.Reader"),
                    ("K2", "Indirect", "Indirect conforms to Lib.Reader"),
                    ("K1", "Lib.MissingType", "heritage"), ("K1", "MissingType", "heritage"),
                ])

    def test_typescript_direct_aliases_accept_grouping_and_type_arguments(self):
        for alias, base in (("", "Reader<string>"), ("type LocalReader = Reader<string>;", "LocalReader"),
                            ("type LocalReader<T> = Reader<T>;", "LocalReader<string>"),
                            ("type LocalReader = (Reader);", "LocalReader"),
                            ("type LocalReader = ((Reader<Array<string>>));", "LocalReader"),
                            ("type LocalReader = Reader;", "LocalReader")):
            with self.subTest(alias=alias):
                code = (f"interface Reader<T> {{ read(): T; }} {alias}\n"
                        f"class Bad implements {base} {{}} class Good implements {base} {{ read() {{}} }}")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["context"]) for f in findings], [("K2", "Bad conforms to Reader")])
        for rhs in ("Reader<string>[]", "(Reader | Other)", "(Reader)\n & Other"):
            decl, = check_config._decl_parse(f"type Alias = {rhs};", "typescript")
            self.assertFalse(decl.bases)

    def test_typescript_interface_alias_chains_and_cycles(self):
        code = """interface Reader { read(): void; }
type LocalReader = Reader;
type Indirect = LocalReader;
type First = Second;
type Second = First;
class Direct implements Reader {}
class Bad implements LocalReader {}
class Nested implements Indirect {}
class Good implements LocalReader { read() {} }
class Cycle implements First {}"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K2", f"{name} conforms to Reader") for name in ("Direct", "Bad", "Nested")])

    def test_typescript_function_expression_implements_method(self):
        for member in ("read(): void {}", "read = () => {};", "read = function () {};",
                       "read = (function () {});", "read = function<T>() {};",
                       "read = ((async function named<Item>(x: Item) {}));", "read = (() => 1);",
                       "read = async function () {};", "read = function named() {};"):
            with self.subTest(member=member):
                code = f"interface Spec {{ read(): void; }} class Good implements Spec {{ {member} }}"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        for value in ("1", "functionReturningNumber()", "function () { return 1; }()",
                      "(function () { return 1; })()", "function<T>() {}\n ()", "(() => 1)()",
                      "function () {}  \n ()", "function () {} && 1", "factory(function () {})", "factory(() => 1)"):
            with self.subTest(value=value):
                code = f"interface Spec {{ read(): void; }} class Bad implements Spec {{ read = {value}; }}"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "read")])

    def test_typescript_callable_fields_with_return_objects_annotations_and_suffixes(self):
        for member in ("= function(): { ok: boolean } { return { ok: true }; }",
                       "= function() {} satisfies () => void", "= function() {} as () => void",
                       "= function() {}.bind(this)", "= (function() {}).bind(this)",
                       ": () => void = fn", ": (value: number) => void = fn"):
            with self.subTest(member=member):
                result = "{ ok: boolean }" if "ok" in member else "void"
                params = "value: number" if "value: number" in member else ""
                code = (f"interface Spec {{ read({params}): {result}; }} function fn() {{}}\n"
                        f"class Good implements Spec {{ read {member}; }}")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        for value in ("function() { return 1; }()", "function() {}.bind(this)()",
                      "function(): { ok: boolean } { return { ok: true }; }()",
                      "function() {}.call(this)", "function() {} as number"):
            with self.subTest(value=value):
                code = f"interface Spec {{ read(): void; }} class Bad implements Spec {{ read = {value}; }}"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "read")])

    def test_typescript_literal_initializers_do_not_implement_methods(self):
        for value in ("false", "true", "null", "undefined", "NaN", "Infinity", "void", "void 0", "this",
                      "(false)", "123", "'text'", "fn()", "fn.bind(this)()", "fn.call(this)"):
            with self.subTest(value=value):
                code = ("function fn() {} interface Spec { read(): void; }\n"
                        f"class Bad implements Spec {{ read: () => void = {value}; }}\n"
                        "class Good implements Spec { read: () => void = fn; }")
                allow = '[language.typescript.globals]\nreason = "Numeric globals"\nnames = ["NaN", "Infinity"]'
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "", allow)
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K2", "read", "Bad conforms to Spec")])

    def test_typescript_callable_evidence_through_constraints_and_references(self):
        library = ("type Handler = () => void; type Alias = Handler; type Data = number; function fn() {} "
                   "const arrow = () => {}; const expression = function() {};")
        for field in ("= function() {} satisfies Handler", "= function() {} satisfies unknown",
                      "= function() {} satisfies { (): void }", "= function() {} as Handler",
                      "= function() {} as Alias", "= function() {} as ExternalHandler",
                      ": () => void = (fn)", ": () => void = fn.bind(this)",
                      ": Handler = (fn)", "= (fn).bind(this)", "= fn.bind(this) satisfies unknown",
                      "= ((fn) as Handler).bind(this)", "= (arrow)", "= expression.bind(this)"):
            with self.subTest(field=field):
                code = ("interface Spec { read(): void; }\n"
                        f"class Good implements Spec {{ read {field}; }}\n"
                        "class Bad implements Spec { read = function() {} as Data; }")
                allow = '[language.typescript.external]\nreason = "Library handler"\nnames = ["ExternalHandler"]'
                findings, _ = self.scan_targets("typescript", "source", (), (library, code), "", allow)
                self.assertEqual([(f["kind"], f["context"]) for f in findings], [("K2", "Bad conforms to Spec")])

    def test_typescript_callable_bindings_are_lexical_and_module_local(self):
        library = "export function fn() {}"
        code = """import { fn as real } from './lib';
export const fn = 42, bad = fn, good = real;
interface Spec { read(): void; }
class Bare implements Spec { read = fn; }
class Annotated implements Spec { read: () => void = (bad); }
class Bound implements Spec { read: () => void = fn.bind(this); }
class Good implements Spec { read: () => void = (real).bind(this); }
class Indirect implements Spec { read = good; }
namespace Inner {
    function fn() {}
    class Local implements Spec { read = fn; }
    const real = false;
    class Shadow implements Spec { read: () => void = real; }
}"""
        other = "export class Missing implements Spec { read = fn; }"
        for order in ((library, code, other), (other, code, library)):
            with self.subTest(order=order):
                findings, _ = self.scan_targets("typescript", "source", (), order, "")
                self.assertCountEqual([(f["kind"], f["context"]) for f in findings], [
                    ("K2", name + " conforms to Spec") for name in
                    ("Bare", "Annotated", "Bound", "Inner.Shadow", "Missing")])

    def test_typescript_distinct_import_sources_and_local_jsx_bindings(self):
        code = """import { fn as real } from './example-0';
import { fn as data } from './example-1';
interface Spec { read(): void; }
class Valid implements Spec { read = real; }
class Invalid implements Spec { read: () => void = data; }
function show() {
    const Heading = 'h1';
    const real = 0;
    class Local implements Spec { read = real; }
    return <section><Heading>{title}</Heading></section>;
}"""
        examples = ("export function fn() {}", "export const fn = 1;", code)
        findings, _ = self.scan_targets("typescript", "source", (), examples, "")
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K2", "Invalid conforms to Spec"), ("K2", "Local conforms to Spec")])

    def test_typescript_satisfies_preserves_only_the_constrained_operand(self):
        for constraint in ("unknown", "() => void", "{ (): void }", "(unknown)", "unknown & {}"):
            for operator in ("&& 1", "? 1 : 0", "+ 1", "|| 1"):
                with self.subTest(constraint=constraint, operator=operator):
                    expr = "function() {} satisfies " + constraint
                    code = ("interface Spec { read(): void; }\n"
                            f"class Good implements Spec {{ read = {expr}; }}\n"
                            f"class Bad implements Spec {{ read = {expr} {operator}; }}")
                    findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["context"]) for f in findings],
                                     [("K2", "Bad conforms to Spec")])

    def test_typescript_callable_requirements_and_fields_resolve_the_same_aliases(self):
        for signature in ("type Handler = () => void;", "interface Handler { (): void }",
                          "interface Handler { label: string; (): void }"):
            with self.subTest(signature=signature):
                library = "export " + signature
                code = """import { Handler as Action } from './lib';
type Alias = Action;
type Count = number;
interface Spec { read: Alias; count: Count; }
class Bad implements Spec { read = 123; count = 1; }
class Good implements Spec { read: Action; count = 1; }
class Method implements Spec { read() {} count = 1; }"""
                findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K2", "read", "Bad conforms to Spec")])

    def test_typescript_callable_evidence_for_object_and_static_members(self):
        for holder in ('const Holder = { read: 1, run() {} };',
                       'class Holder { static read = 1; static run() {} }',
                       'const Holder = { "read": 1, "run": () => {} };'):
            with self.subTest(holder=holder):
                code = holder + """
interface Spec { read(): void; }
class Bad implements Spec { read: () => void = Holder.read; }
class Good implements Spec { read = Holder.run; }"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["context"]) for f in findings], [("K2", "Bad conforms to Spec")])

    def test_typescript_type_suffixes_end_before_value_operators(self):
        for constraint in ("satisfies unknown", "as () => void", "as (() => void)",
                           "satisfies unknown extends string ? never : unknown"):
            for operator in ("&& 1", "? 1 : 0"):
                for gap in (" ", "\n    "):
                    with self.subTest(constraint=constraint, operator=operator, gap=gap):
                        expr = f"function() {{}} {constraint}"
                        code = f"""interface Spec {{ read(): void; }}
const fn = {expr}{gap}{operator};
class Indirect implements Spec {{ read = fn; }}
class Bad implements Spec {{ read = {expr}{gap}{operator}; }}
class Good implements Spec {{ read = {expr}; }}"""
                        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                              [("K2", name + " conforms to Spec") for name in ("Bad", "Indirect")])

    def test_typescript_parameter_shadowing_is_local_to_the_body(self):
        code = """function fn() {}
interface Spec { read(): void; }
function show(fn: number, other: () => void) {
    class Bad implements Spec { read = fn; }
    class Good implements Spec { read = other; }
}
const inner = (fn: number, run: () => void) => {
    class Shadow implements Spec { read = fn; }
    class Callable implements Spec { read = run; }
};
class Outside implements Spec { read = fn; }"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K2", name + " conforms to Spec") for name in ("Bad", "Shadow")])

    def test_typescript_annotated_arrow_parameter_shadowing(self):
        for result in ("void", "Promise<void>", "{ value: number }", "() => void"):
            with self.subTest(result=result):
                code = f"""function fn() {{}}
interface Spec {{ read(): void; }}
const show = (fn: number, other: () => void): {result} => {{
    class Bad implements Spec {{ read = fn; }}
    class Good implements Spec {{ read = other; }}
    throw 0;
}};
class Outside implements Spec {{ read = fn; }}"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["context"]) for f in findings],
                                 [("K2", "Bad conforms to Spec")])

    def test_typescript_value_parameter_is_local_to_the_body(self):
        for signature in ("function run(Factory: () => void)", "const run = (Factory: () => void): void =>"):
            with self.subTest(signature=signature):
                code = signature + """ {
    Factory();
    type Result = typeof Factory;
    let invalid: Factory;
}
Factory();
type Missing = typeof Factory;"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["context"], f["line"]) for f in findings],
                                 [("K1", "Factory", "type", 5), ("K1", "Factory", "call", 7),
                                  ("K1", "Factory", "typeof", 8)])

    def test_typescript_separate_exports_preserve_local_evidence(self):
        for declaration in ("function fn() {}", "const fn = () => {};"):
            for export, clause in (("export { fn };", "{ fn }"), ("export {fn};", "{fn}"),
                                   ("export default fn;", "fn"),
                                   ("export default fn;", "readFn"),
                                   ("export { fn as run };", "{ run as fn }")):
                with self.subTest(declaration=declaration, export=export):
                    library = f"{declaration} {export} export const data = 42;"
                    code = f"""import {clause} from "./example-0";
import {{ data }} from "./example-0";
interface Spec {{ read(): void; }}
class Good implements Spec {{ read = fn; }}
class Bad implements Spec {{ read = data; }}"""
                    if clause == "readFn":
                        code = code.replace("read = fn;", "read = readFn;")
                    findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
                    self.assertEqual([(f["kind"], f["context"]) for f in findings], [("K2", "Bad conforms to Spec")])

    def test_typescript_imports_require_the_published_name(self):
        for library, valid, invalid in (
            ("function fn() {} export { fn as run };", "{ run as fn }", "{ fn }"),
            ("function fn() {} export default fn;", "fn", "{ fn }"),
            ("export default function fn() {}", "fn", "{ fn }"),
            ("export function fn() {}", "{ fn }", "fn"),
            ("function fn() {} export { fn as default };", "fn", "{ fn }"),
        ):
            for clause in (valid, invalid):
                with self.subTest(library=library, clause=clause):
                    code = f"""import {clause} from "./example-0";
interface Spec {{ read(): void; }}
class Example implements Spec {{ read = fn; }}"""
                    other = "export function fn() {} export default fn;"
                    findings, _ = self.scan_targets("typescript", "source", (), (library, other, code), "")
                    self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                     [] if clause == valid else [("K2", "read")])

    def test_typescript_default_exports_classify_the_whole_expression(self):
        consumer = """import run from "./example-0";
interface Spec { read(): void; }
class Example implements Spec { read = run; }"""
        for expr, callable_value in (("fn", True), ("(fn)", True), ("() => {}", True),
                                     ("function () {}", True), ("fn && 1", False),
                                     ("fn ? 1 : 0", False), ("(fn)\n && 1", False)):
            with self.subTest(expr=expr):
                library = f"function fn() {{}} export default {expr};"
                findings, _ = self.scan_targets("typescript", "source", (), (library, consumer), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                 [] if callable_value else [("K2", "read")])

    def test_typescript_exported_interfaces_keep_their_defining_bases(self):
        for prefix, suffix, clause in (
            ("", " export { Spec as Reader };", "{ Reader }"),
            ("", " export type { Spec as Reader };", "type { Reader }"),
            ("export default ", "", "Reader"),
            ("", " export { Spec as default };", "Reader"),
        ):
            with self.subTest(prefix=prefix, suffix=suffix):
                library = ("interface Parent { open(): void; }\n"
                           + prefix + "interface Spec extends Parent { read(): void; }" + suffix)
                code = f"""import {clause} from "./example-0";
interface Parent {{ unrelated(): void; }}
class Empty implements Reader {{}}
class Partial implements Reader {{ read() {{}} }}
class Good implements Reader {{ open() {{}} read() {{}} }}"""
                findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K2", "Empty"), ("K2", "open")])

    def test_typescript_default_import_value_queries_keep_the_local_spelling(self):
        library = "export default class Holder { static make() {} }"
        for name in ("Holder", "Renamed"):
            with self.subTest(name=name):
                code = f"""import {name} from "./example-0";
type Valid = typeof {name}.make;
type Invalid = typeof {name}.missing;"""
                findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", name + ".missing")])

    def test_typescript_conformance_and_inherited_statics_select_the_module(self):
        read = "export interface Spec { read(): void; } export class Base { static make() {} }"
        write = "export interface Spec { write(): void; } export class Base {}"
        for libraries in ((read, write), (write, read)):
            with self.subTest(libraries=libraries):
                code = f"""import {{ Spec, Base as WithMethod }} from "./example-{libraries.index(read)}";
import {{ Base }} from "./example-{libraries.index(write)}";
export class Model extends Base implements Spec {{ read() {{}} }}
class Good extends WithMethod {{}}
type Value = typeof Model.make | typeof Good.make;"""
                empty = f"""import {{ Spec }} from "./example-{libraries.index(read)}";
export class Model implements Spec {{}}"""
                for pair in ((code, empty), (empty, code)):
                    findings, _ = self.scan_targets("typescript", "source", (), (*libraries, *pair), "")
                    self.assertCountEqual([(f["kind"], f["name"], Path(f["file"]).stem) for f in findings],
                                          [("K1", "Model.make", f"example-{2 + pair.index(code)}"),
                                           ("K2", "Model", f"example-{2 + pair.index(empty)}")])

    def test_typescript_ambiguous_members_require_agreement(self):
        for callable_member, data_member in (
            ("export class Holder { static make() {} }", "export class Holder { static make = 1; }"),
            ("export const Holder = { make() {} };", "export const Holder = { make: 1 };"),
            ("function fn() {} export const Holder = { make: fn };",
             "const fn = 1; export const Holder = { make: fn };"),
        ):
            for pair in ((callable_member, data_member), (data_member, callable_member),
                         (callable_member, callable_member), (callable_member, "export class Holder {}")):
                for module in ("generated", "example-0", "example-1"):
                    with self.subTest(pair=pair, module=module):
                        code = f"""import {{ Holder }} from "./{module}";
interface Spec {{ read(): void; }}
class Example implements Spec {{ read = Holder.make; }}"""
                        selected = pair if module == "generated" else (pair[int(module[-1])],)
                        findings, _ = self.scan_targets("typescript", "source", (), (*pair, code), "")
                        self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                         [] if all(v == callable_member for v in selected) else [("K2", "read")])

    def test_typescript_inherited_statics_need_agreement_until_overridden(self):
        sources = ("export class Base { static make() {} }", "export class Base { static make = 1; }")
        code = """import { Base } from "./generated";
class Holder extends Base {}
class Override extends Base { static make() {} }
interface Spec { read(): void; }
class Bad implements Spec { read = Holder.make; }
class Good implements Spec { read = Override.make; }"""
        for pair in (sources, sources[::-1]):
            with self.subTest(pair=pair):
                findings, _ = self.scan_targets("typescript", "source", (), (*pair, code), "")
                self.assertEqual([(f["kind"], f["context"]) for f in findings],
                                 [("K2", "Bad conforms to Spec")])

    def test_typescript_imported_callable_types_select_the_exporting_module(self):
        library = ("export type Handler = () => void;", "export type Handler = number;")
        for order in (library, library[::-1]):
            for i, source in enumerate(order):
                with self.subTest(source=source, index=i):
                    code = f"""import {{ Handler as Action }} from "./example-{i}";
interface Spec {{ read: Action; }}
class Data implements Spec {{ read = 42; }}
class Callable implements Spec {{ read() {{}} }}"""
                    findings, _ = self.scan_targets("typescript", "source", (), (*order, code), "")
                    expected = [] if "number" in source else [("K2", "Data conforms to Spec")]
                    self.assertEqual([(f["kind"], f["context"]) for f in findings], expected)

    def test_typescript_alias_call_signatures_in_any_position(self):
        for signature in ("ready: boolean; (): void;", "(): void; ready: boolean;",
                          "ready: boolean\n (): void;", "ready: boolean;"):
            code = f"""type Handler = {{ {signature} }};
interface Spec {{ read: Handler; }}
class Data implements Spec {{ read = {{ ready: true }}; }}
class Good implements Spec {{ read: Handler; }}"""
            findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
            self.assertEqual([(f["kind"], f["name"]) for f in findings],
                             [("K2", "read")] if "()" in signature else [])

    def test_typescript_namespace_access_depends_on_use_site(self):
        code = """namespace Lib {
    class Hidden {}
    type Internal = typeof Hidden;
    const Local = 1;
    type LocalType = typeof Local;
    export class Open {}
}
type External = Lib.Hidden | Lib.Open;
new (Lib.Hidden)(); new (Lib.Open)();
type Query = typeof Lib.Hidden | typeof Lib.Open;"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K1", "Lib.Hidden", kind) for kind in ("type", "ctor", "typeof")])

    def test_typescript_dotted_and_ambient_namespace_exports(self):
        for declaration, path in (("namespace Lib.Nested { export const ok = 1; }", "Lib.Nested.ok"),
                                  ("declare namespace Lib { function active(): void; }", "Lib.active"),
                                  ("namespace Lib { export namespace Nested { export const ok = 1; } }",
                                   "Lib.Nested.ok")):
            with self.subTest(declaration=declaration):
                code = declaration + f"\ntype Value = typeof {path} | typeof Lib.missing;"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Lib.missing")])

    def test_typescript_value_paths_follow_bases_and_object_aliases(self):
        code = """class Base { static make() {} static data = { "item": 1 }; }
class Models extends Base {}
const item = { "make": 1, nested: { 'ok': true } };
const Alias = item;
type Good = typeof Models.make | typeof Models.prototype | typeof Models.data.item
          | typeof item.make | typeof Alias.make | typeof Alias.nested.ok;
type Bad = typeof Models.data.wrong | typeof Alias.absent;"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                              [("K1", "Models.data.wrong"), ("K1", "Alias.absent")])

    def test_typescript_renamed_imports_keep_their_static_value_paths(self):
        library = "export class Models { static make() {} }"
        code = """import { Models as Api } from "./example-0";
type Value = typeof Api.make | typeof Api.missing;
interface Spec { read(): void; }
class Good implements Spec { read = Api.make; }"""
        findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Models.missing")])

    def test_typescript_namespace_enum_variants_keep_lexical_ownership(self):
        for prefix in ("", "export "):
            with self.subTest(prefix=prefix):
                code = f"""namespace Lib {{
    {prefix}enum Color {{ Red = 1 }}
    type Choice = Color.Red;
    type Value = typeof Color.Red;
}}
type Outer = Lib.Color.Red;
type Query = typeof Lib.Color.Red;"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [] if prefix else [("K1", "Lib.Color.Red", kind) for kind in ("type", "typeof")])

    def test_typescript_literal_keys_preserve_member_boundaries(self):
        for owner in ('const Models = { "a.b"() {}, a: { b: 1 } };',
                      'class Models { static "a.b"() {} static a = { b: 1 }; }'):
            with self.subTest(owner=owner):
                code = owner + """
interface Spec { read(): void; }
class Good implements Spec { read = Models["a.b"]; }
class Bad implements Spec { read = Models.a.b; }
const Literal = { "a.b": 1 };
type Invalid = typeof Literal.a.b;
type Valid = typeof Models.a.b;"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", "Literal.a.b"), ("K2", "read")])

    def test_typescript_literal_brackets_resolve_known_methods_only(self):
        for owner in ("const Holder = { read() {}, data: 1 };",
                      "class Holder { static read() {} static data = 1; }"):
            with self.subTest(owner=owner):
                code = owner + """
interface Spec { read(): void; }
class Good implements Spec { read = Holder["read"]; }
class Grouped implements Spec { read = (Holder)['read']; }
class Bad implements Spec { read = Holder["data"]; }
class Unknown implements Spec { read = Holder["missing"]; }
class Dynamic implements Spec { read = Holder[read]; }"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                      [("K2", name + " conforms to Spec") for name in ("Bad", "Unknown", "Dynamic")])

    def test_typescript_optional_brackets_require_a_known_callable(self):
        code = """interface Spec { read(): void; }
const Holder = { 0() {}, read() {}, data: 1, nested: { run() {} } };
class Numeric implements Spec { read = Holder?.[0]; }
class Named implements Spec { read = Holder?.["read"]; }
class Chained implements Spec { read = (Holder)?.["nested"]?.run; }
class Data implements Spec { read = Holder?.["data"]; }
class Missing implements Spec { read = Holder?.[1]; }
class Dynamic implements Spec { read = Holder?.[read]; }"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K2", name + " conforms to Spec") for name in ("Data", "Missing", "Dynamic")])

    def test_typescript_constant_template_keys(self):
        code = """interface Spec { [`read`](): void; }
const Holder = { 0() {}, read: 1, [`run`]() {} };
class Named implements Spec { read() {} }
class Numeric implements Spec { 0() {} }
class Callable implements Spec { read = Holder?.[`run`]; }
class Data implements Spec { read = Holder?.[`read`]; }
class Dynamic implements Spec { read = Holder[`${key}`]; }"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K2", "read", name + " conforms to Spec") for name in ("Numeric", "Data", "Dynamic")])

    def test_typescript_const_asserted_property_keys(self):
        for key in ('"read" as const', '`read` as const', '("read" as const)'):
            with self.subTest(key=key):
                code = f"""interface Spec {{ [{key}](): void; }}
const Holder = {{ read() {{}}, 0: 1 }};
class Empty implements Spec {{}}
class Named implements Spec {{ read() {{}} }}
class Indirect implements Spec {{ read = Holder?.[{key}]; }}
class Wrong implements Spec {{ 0() {{}} }}
Holder[{key}]();
MissingType?.[{key}]();"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K2", "Empty", "Empty conforms to Spec"),
                                       ("K2", "read", "Wrong conforms to Spec"),
                                       ("K1", "MissingType", "receiver")])

    def test_typescript_reexports_preserve_the_origin_through_each_hop(self):
        library = "export interface Spec { read(): void; } export function fn() {}"
        other = "export interface Spec { write(): void; } export const fn = 0;"
        for barrel in ('export { Spec, fn } from "./example-0";',
                       'import { Spec, fn } from "./example-0"; export { Spec, fn };',
                       'import { Spec as Local, fn as run } from "./example-0"; '
                       'export { Local as Spec, run as fn };'):
            with self.subTest(barrel=barrel):
                rename = 'export { Spec as Reader, fn as default } from "./example-2";'
                code = """import run, { Reader } from "./example-3";
class Empty implements Reader {}
class Good implements Reader { read = run; }"""
                findings, stats = self.scan_targets("typescript", "source", (),
                                                    (library, other, barrel, rename, code), "")
                self.assertEqual(stats["k2_checked"], 2)
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "Empty")])

    def test_typescript_matched_imports_and_enum_members_cannot_borrow_names(self):
        provider = "export enum Color { Red } export interface Other {}"
        other = "export enum Color { Blue } export interface Spec { read(): void; }"
        for clause, root in (("{ Color }", "Color"), ("{ Color as Tone }", "Tone"), ("* as Lib", "Lib.Color")):
            with self.subTest(clause=clause):
                code = f"""import {{ Spec, Other }} from "./example-0";
import {clause} from "./example-1";
class Empty implements Spec {{}}
type Choice = {root}.Red | {root}.Blue;
type Query = typeof {root}.Red | typeof {root}.Blue;"""
                findings, stats = self.scan_targets("typescript", "source", (), (provider, other, code), "")
                self.assertEqual(stats["k2_checked"], 0)
                self.assertCountEqual([(f["kind"], f["name"].split(".")[-1], f["context"]) for f in findings],
                                      [("K1", "Spec", "import"), ("K1", "Red", "type"), ("K1", "Red", "typeof")])

    def test_typescript_matching_dependency_keeps_its_declarations_and_imports(self):
        sdk = ('export class Base { static run() {} }',
               'import { Base } from "./example-0"; export class Holder extends Base {} '
               'export interface Spec { read(): void; }')
        app = """export class Base { static run = 0; }
export class Holder {}
export interface Spec { write(): void; }
import { Spec as Reader, Holder as Remote } from "./example-1";
class Bad implements Reader {}
class Good implements Reader { read = Remote.run; }
type Query = typeof Remote.run;"""
        findings, stats = self.scan_targets("typescript", "sdk", ("app",), sdk, app)
        self.assertEqual(stats["k2_checked"], 2)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "Bad")])
        for name in ("Spec", "Holder"):
            self.assertTrue(any(key[:2] == ("app", name) and "example-1.toml" in key[-1]
                                and key[-1].endswith("(sdk)") for key in stats["accepted"]))

    def test_typescript_type_only_edges_do_not_publish_runtime_values(self):
        for export, clause in (("type { fn }", "{ fn }"), ("{ type fn }", "{ fn }"),
                               ("{ fn }", "type { fn }"), ("{ fn }", "{ type fn }"),
                               ("{ fn }", "type * as Lib"), ("{ fn }", "{ fn }")):
            with self.subTest(export=export, clause=clause):
                source = f"function fn() {{}} export {export}; export interface Spec {{ read(): void; }}"
                value = "Lib.fn" if "*" in clause else "fn"
                code = f"""import {clause} from "./example-0";
import type {{ Spec }} from "./example-0";
class Impl implements Spec {{ read = {value}; }}"""
                findings, stats = self.scan_targets("typescript", "source", (), (source, code), "")
                self.assertEqual(stats["k2_checked"], 1)
                self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                 [("K2", "read")] if "type" in export + clause else [])

    def test_typescript_object_members_belong_to_the_complete_expression(self):
        for expr in ("{ read() {} }", "({ read() {} })", "{ read() {} } as const",
                     "{ read() {} } && 1", "{ read() {} } ? 1 : 0", "({ read() {} }) && 1"):
            with self.subTest(expr=expr):
                code = f"""import holder from "./example-0";
const local = {expr};
interface Spec {{ read(): void; }}
class Direct implements Spec {{ read = local.read; }}
class Imported implements Spec {{ read = holder.read; }}"""
                findings, _ = self.scan_targets("typescript", "source", (), (f"export default {expr};", code), "")
                expected = ["Direct", "Imported"] if "1" in expr else []
                self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                      [("K2", name + " conforms to Spec") for name in expected])

    def test_typescript_instance_inheritance_requires_candidate_agreement(self):
        good = "export class Base { read() {} }"
        for other in ("export class Base {}", "export class Base { read = 1; }",
                      "export class Base { read = () => 1; }"):
            for pair in ((good, other), (other, good)):
                for module in ("generated", "example-0", "example-1"):
                    with self.subTest(pair=pair, module=module):
                        code = f"""import {{ Base }} from "./{module}";
interface Spec {{ read(): void; }}
class Mid extends Base {{}}
class Example extends Mid implements Spec {{}}
class Override extends Mid implements Spec {{ read() {{}} }}
class Data extends Mid implements Spec {{ read = 0; }}"""
                        findings, stats = self.scan_targets("typescript", "source", (), (*pair, code), "")
                        self.assertEqual(stats["k2_checked"], 3)
                        selected = pair if module == "generated" else (pair[int(module[-1])],)
                        expected = ["Data"] if all(v == good or "=>" in v for v in selected) else ["Example", "Data"]
                        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                              [("K2", name + " conforms to Spec") for name in expected])

    def test_typescript_arrow_return_object_and_expression_parameter_scopes(self):
        code = """function fn() {}
interface Spec { read(): void; }
const show = (fn: number, run: () => void): () => { value: number } => {
    class Bad implements Spec { read = fn; }
    class Good implements Spec { read = run; }
    return () => ({ value: fn });
};
class Outside implements Spec { read = fn; }
const run = (Factory: () => number) => Factory();
const inline = (Factory: () => number): number => Factory(), after = Factory();
const Obj = { run(Factory: () => number) { return Factory(); }, other() { Factory(); } };
Factory();"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                              [("K2", "read", 5)] + [("K1", "Factory", line) for line in (11, 12, 13)])

    def test_typescript_local_aliases_and_queries_use_the_lexical_binding(self):
        code = """function make() {
    const Factory = () => 42;
    const Alias = Factory;
    const Holder = { read() {} };
    type Good = typeof Holder.read;
    type Bad = typeof Holder.missing;
    return Alias();
}
Factory();
type Missing = typeof Holder.read;"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                              [("K1", "Holder.missing", 7), ("K1", "Factory", 10), ("K1", "Holder", 11)])

    def test_typescript_nominal_names_are_lexical_in_both_checks(self):
        code = """interface Spec { read(): void; }
function outer() {
    interface Spec { write(): void; }
    class Inner implements Spec { write() {} }
    type Alias = Spec;
    class Missing implements Alias {}
    let valid: Inner;
}
function sibling() { let invalid: Inner; }
class Top implements Spec { read() {} }
let invalid: Inner;"""
        findings, stats = self.scan_targets("typescript", "source", (), (code, "let other: Inner;"), "")
        self.assertEqual(stats["k2_checked"], 3)
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                              [("K2", "Missing")] + [("K1", "Inner")] * 3)

    def test_typescript_exported_namespace_alias_keeps_qualified_descendants(self):
        for export, clause in (("export { Lib as Api };", "{ Api }"), ("export default Lib;", "Api"),
                               ("export { Lib as default };", "Api")):
            with self.subTest(export=export):
                library = """namespace Lib {
    export interface Spec { read(): void; }
    export class Holder { static run() {} }
    interface Hidden {}
} """ + export
                other = "export namespace Lib { export interface Spec { other(): void; } export interface Hidden {} }"
                code = f"""import {clause} from "./example-0";
class Empty implements Api.Spec {{}}
class Good implements Api.Spec {{ read = Api.Holder.run; }}
type Valid = typeof Api.Holder.run;
let invalid: Api.Hidden;"""
                findings, stats = self.scan_targets("typescript", "source", (), (library, other, code), "")
                self.assertEqual(stats["k2_checked"], 2)
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K2", "Empty"), ("K1", "Api.Hidden")])

    def test_typescript_namespace_privacy_and_local_member_evidence(self):
        code = """namespace Lib { class Hidden {} export class Open {} }
namespace Lib { let bad: Hidden; let good: Open; }
function show() {
    interface Spec { read(): void; }
    const Holder = { read() {} };
    class Bad implements Spec { read: () => void = Holder.missing; }
    class Good implements Spec { read: () => void = Holder.read; }
}"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 2)
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Hidden"), ("K2", "read")])

    def test_typescript_generated_jsx_paths_and_type_owners_stay_distinct(self):
        library = "export const Context = createContext(); export enum Color { Red }"
        code = """import { Context, Color } from "./generated";
function View() { return <Context.Provider value={1}></Context.Provider>; }
type Choice = Array<Color.Red | Color.Blue>;"""
        findings, _ = self.scan_targets("typescript", "source", (), (library, code), "")
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Color.Blue")])

    def test_typescript_reexport_cycles_and_type_only_hops_cannot_borrow_evidence(self):
        for barrel in ('export type { fn as run } from "./example-0";',
                       'import type { fn } from "./example-0"; export { fn as run };',
                       'export { run } from "./example-2";'):
            with self.subTest(barrel=barrel):
                source = "export function fn() {} export function run() {}"
                forward = 'export { run } from "./example-1";'
                code = """import { run } from "./example-2";
interface Spec { read(): void; }
class Bad implements Spec { read = run; }"""
                findings, _ = self.scan_targets("typescript", "source", (), (source, barrel, forward, code), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "read")])

    def test_typescript_only_extends_supplies_instance_and_static_members(self):
        code = """class Extra { flag = true; }
class Base { read() {} static run() {} }
interface Spec { read(): void; }
class Good extends Base implements Extra, Spec { flag = true; }
class Bad implements Base, Spec {}
class Direct implements Spec { read = Good.run; }
class Indirect implements Spec { read = Bad.run; }
type Query = typeof Good.run | typeof Bad.run;"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 4)
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K1", "typeof"), ("K2", "Bad conforms to Spec"),
                               ("K2", "Indirect conforms to Spec")])
        self.assertEqual(findings[0]["name"], "Bad.run")

    def test_typescript_runtime_inheritance_preserves_erased_edges(self):
        provider = "export class Base { read() {} static read() {} }"
        for export, clause in (("{ Base }", "{ Base }"), ("{ Base }", "type { Base }"),
                               ("type { Base }", "{ Base }"), ("{ type Base }", "{ Base }")):
            with self.subTest(export=export, clause=clause):
                barrel = f'export {export} from "./example-0";'
                code = f'import {clause} from "./example-1";' + """
interface Spec { read(): void; }
class Mid extends Base {}
class Derived extends Mid implements Spec {}
class Probe implements Spec { read = Derived.read; }
class Direct implements Spec { read = Base.read; }
class Override extends Mid implements Spec { read() {} static read() {} }
class Own implements Spec { read = Override.read; }
type Query = typeof Derived.read;"""
                findings, stats = self.scan_targets("typescript", "source", (), (provider, barrel, code), "")
                self.assertEqual(stats["k2_checked"], 5)
                expected = ("Derived", "Probe", "Direct") if "type" in export + clause else ()
                self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                      [("K2", name + " conforms to Spec") for name in expected])

    def test_typescript_superclass_aliases_cannot_reenter_member_lookup(self):
        code = """interface Spec { read(): void; }
class Base { read() {} static run() {} }
const Parent = Base;
class Good extends Parent implements Spec {}
class Static implements Spec { read = Good.run; }
class Circular extends Circular.Parent implements Spec {}"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 3)
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                              [("K1", "Circular.Parent"), ("K2", "Circular")])

    def test_typescript_assertions_preserve_objects_but_accessors_are_not_methods(self):
        for expr in ("{ read() {} }!", "(({ read() {} }!) as const)!", "{ read() {} }! && 1",
                     "{ set read(value: number) {} }", "{ get read() { return 1; }, set read(v) {} }",
                     "{ set() {}, read() {} }"):
            with self.subTest(expr=expr):
                code = f"""import Remote from "./example-0";
const Holder = {expr};
interface Spec {{ read(): void; }}
class Local implements Spec {{ read = Holder.read; }}
class Imported implements Spec {{ read = Remote.read; }}
type Query = typeof Holder.read | typeof Remote.read;"""
                findings, stats = self.scan_targets("typescript", "source", (), (f"export default {expr};", code), "")
                self.assertEqual(stats["k2_checked"], 2)
                expected = [("K2", "read")] * 2 if "set read" in expr or "&&" in expr else []
                if "&&" in expr:
                    expected.extend([("K1", "Holder.read"), ("K1", "Remote.read")])
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings], expected)

    def test_typescript_namespace_reexports_retain_the_selected_module(self):
        provider = "export interface Spec { read(): void; } export function fn() {}"
        other = "export interface Spec { write(): void; } export const fn = 1; export class Hidden {}"
        for barrel in ('import * as Lib from "./example-0"; export { Lib as Api };',
                       'export * as Api from "./example-0";',
                       'export type * as Api from "./example-0";',
                       'import type * as Lib from "./example-0"; export { Lib as Api };'):
            with self.subTest(barrel=barrel):
                hop = 'export { Api as Tools } from "./example-2";'
                code = """import { Tools as Api } from "./example-3";
class Empty implements Api.Spec {}
class Item implements Api.Spec { read = Api.fn; }
let invalid: Api.Hidden;
type Query = typeof Api.fn;"""
                snippets = (provider, other, barrel, hop, code)
                findings, stats = self.scan_targets("typescript", "source", (), snippets, "")
                self.assertEqual(stats["k2_checked"], 2)
                expected = [("K1", "Tools.Hidden"), ("K2", "Empty")]
                if "type" in barrel:
                    expected.append(("K2", "read"))
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings], expected)

    def test_typescript_reexports_validate_source_without_binding_it_locally(self):
        for clause in ("type { MissingType, Known }", "{ type MissingType as Alias, Known }",
                       "{ MissingType as Alias, Known }"):
            with self.subTest(clause=clause):
                code = f'export {clause} from "./example-0";\nlet bad: Alias;'
                findings, _ = self.scan_targets("typescript", "source", (), (
                    "export interface Known {}", "export interface MissingType {}", code), "")
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K1", "MissingType", "import"), ("K1", "Alias", "type")])
        for statement in ("import Missing", "import { default as Missing }", "export { default as Missing }"):
            with self.subTest(statement=statement):
                consumer = f'{statement} from "./example-0";'
                findings, _ = self.scan_targets("typescript", "source", (), ("export class Other {}", consumer), "")
                self.assertEqual([(f["name"], f["context"]) for f in findings], [("Missing", "import")])

    def test_typescript_unrenamed_default_reexports_check_the_provider(self):
        for clause in ("{ default }", "type { default }", "{ type default }"):
            with self.subTest(clause=clause):
                barrel = f'export {clause} from "./example-0";'
                consumer = 'import type Model from "./example-1"; let item: Model;'
                findings, _ = self.scan_targets("typescript", "source", (), (
                    "export default class Model {}", barrel, consumer), "")
                self.assertEqual(findings, [])
                findings, _ = self.scan_targets("typescript", "source", (), (
                    "export class Model {}", barrel), "")
                self.assertEqual([(f["name"], f["context"]) for f in findings], [("default", "import")])

    def test_typescript_local_type_exports_require_a_local_source(self):
        for clause in ("type { MissingType }", "type {MissingType}", "type { MissingType as Api }",
                       "{ type MissingType as Api }"):
            with self.subTest(clause=clause):
                code = f"""export {clause};
export type {{Project}}Props = {{ data: string }};
export type {{ Local as Public, Imported }};
interface Local {{}}
import type {{ Remote as Imported }} from "./example-0";"""
                findings, _ = self.scan_targets("typescript", "source", (), (
                    "export interface Remote {} export type MissingType = string;", code), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType")])

    def test_typescript_local_exports_validate_the_original_name(self):
        for clause in ("MissingType", "MissingType as Api", "MissingType as default"):
            with self.subTest(clause=clause):
                code = f"""export {{ {clause}, Local as Public, Imported, Factory }};
interface Local {{}}
function Factory() {{}}
import {{ Remote as Imported }} from "./example-0";"""
                findings, _ = self.scan_targets("typescript", "source", (), (
                    "export class Remote {} export class MissingType {}", code), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "MissingType", "export")])

    def test_typescript_default_identifier_exports_validate_the_source(self):
        for expr in ("MissingType", "(MissingType)", "((MissingType))"):
            with self.subTest(expr=expr):
                provider = "export class MissingType {}"
                for prefix in ("", "class MissingType {}", 'import { MissingType } from "./example-0";'):
                    code = f"{prefix} export default {expr};"
                    findings, _ = self.scan_targets("typescript", "source", (), (provider, code), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if prefix else [("K1", "MissingType", "export")])

    def test_typescript_only_default_expressions_can_export_platform_globals(self):
        allow = """[language.typescript.platform]
reason = "Platform globals"
names = ["Uint8Array", "TextEncoder", "Math", "Infinity"]"""
        expressions = ("Uint8Array", "(TextEncoder)", "((Math))", "Infinity", "(MissingType)")
        snippets = [f"export default {expr};" for expr in expressions]
        snippets.append("export { Uint8Array, TextEncoder as default };")
        findings, stats = self.scan_targets("typescript", "source", (), snippets, "", allow)
        self.assertEqual(stats["accepted_kinds"].get("allow"), 4)
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K1", name, "export") for name in ("MissingType", "Uint8Array", "TextEncoder")])

    def test_typescript_platform_default_imports(self):
        allow = """[language.typescript.platform]
reason = "Platform globals"
names = ["Uint8Array", "TextEncoder"]"""
        consumer = 'import Bytes from "./example-0"; new Bytes();'
        for expr in ("Uint8Array", "(TextEncoder)", "(Uint8Array as unknown)!", "MissingType"):
            with self.subTest(expr=expr):
                provider = f"export default {expr};"
                findings, _ = self.scan_targets("typescript", "source", (), (provider, consumer), "", allow)
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K1", "MissingType", "export"), ("K1", "Bytes", "import")]
                                      if expr == "MissingType" else [])

    def test_typescript_asserted_default_identifiers(self):
        for expr in ("MissingType!", "(MissingType as unknown)", "MissingType satisfies unknown",
                     "((MissingType!) as unknown) satisfies unknown"):
            with self.subTest(expr=expr):
                for prefix in ("", "class MissingType {}"):
                    code = f"{prefix} export default {expr};"
                    findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if prefix else [("K1", "MissingType", "export")])

    def test_typescript_literal_default_imports(self):
        consumer = 'import Enabled from "./example-0"; if (Enabled) {}'
        for literal in ("true", "false", "null", "undefined"):
            assertion = " as const" if literal in ("true", "false") else " as unknown"
            for suffix in ("", assertion):
                for exported in (False, True):
                    with self.subTest(literal=literal, suffix=suffix, exported=exported):
                        prefix = "export default" if exported else "export const flag ="
                        provider = f"{prefix} {literal}{suffix};"
                        findings, _ = self.scan_targets("typescript", "source", (), (provider, consumer), "")
                        self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                         [] if exported else [("K1", "Enabled")])

    def test_typescript_default_export_respects_shadowed_undefined(self):
        consumer = """import run from "./example-0";
interface Spec { read(): void; }
class Example implements Spec { read = run; }"""
        for binding in ("", "const undefined = () => {};"):
            with self.subTest(binding=binding):
                provider = f"{binding} export default undefined;"
                findings, _ = self.scan_targets("typescript", "source", (), (provider, consumer), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                 [] if binding else [("K2", "read")])

    def test_typescript_callable_fields_resolve_shadowed_undefined(self):
        for binding in ("", "const undefined = () => {};", "const undefined = 1;"):
            for imported in (False, True):
                with self.subTest(binding=binding, imported=imported):
                    field = "run" if imported else "undefined"
                    code = ("interface Spec { read(): void; }\n"
                            f"class Example implements Spec {{ read = {field}; }}")
                    if imported:
                        examples = (f"{binding} const alias = undefined; export default alias;",
                                    'import run from "./example-0";\n' + code)
                    else:
                        examples = ("export {};\n" + binding + "\n" + code,)
                    findings, _ = self.scan_targets("typescript", "source", (), examples, "")
                    self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                     [] if "=>" in binding else [("K2", "read")])

    def test_typescript_angle_asserted_default_identifiers(self):
        consumer = 'import Value from "./example-0";'
        for expr in ("<unknown>MissingType", "(<unknown>(MissingType))", "<unknown>(MissingType as any)"):
            for prefix in ("", "class MissingType {}"):
                with self.subTest(expr=expr, prefix=prefix):
                    provider = f"{prefix} export default {expr};"
                    findings, _ = self.scan_targets("typescript", "source", (), (provider, consumer), "")
                    self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                          [] if prefix else [("K1", "MissingType", "export"),
                                                             ("K1", "Value", "import")])

    def test_typescript_grouped_receiver_calls(self):
        for expr in ("(MissingType).make()", "(MissingType.make)()", "(MissingType?.make)?.()",
                     '((MissingType))["make"]()', "(MissingType as any).make()",
                     "((MissingType as any)?.make)?.<number>()"):
            with self.subTest(expr=expr):
                code = f"const Known = {{ make() {{}} }}; {expr.replace('MissingType', 'Known')}; {expr};"
                self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("MissingType", 0, "receiver")])
        self.assertEqual(check_config._decl_type_uses("wrap(Input).make(); wrap((Input.make))();", "typescript"), [])

    def test_typescript_optional_and_literal_receiver_calls(self):
        for suffix in (".make?.()", '["make"]()', '?.["make"]()', '?.["make"]?.()',
                       "[`make`]()", "?.[`make`]?.()", "?.make?.<number>()"):
            with self.subTest(suffix=suffix):
                code = f"const Known = {{ make() {{}} }}; Known{suffix}; MissingType{suffix};"
                self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("MissingType", 0, "receiver")])

    def test_typescript_erased_candidates_disagree_with_runtime_exports(self):
        provider = "export function fn() {} export class Base { read() {} }"
        for other in ('export type { fn, Base } from "./example-0";',
                      'function fn() {} class Base { read() {} } export { type fn, type Base };',
                      'export { fn, Base } from "./example-0";'):
            for module in ("example-0", "example-1", "generated"):
                with self.subTest(other=other, module=module):
                    code = f'import {{ fn, Base }} from "./{module}";' + """
interface Spec { read(): void; }
class Direct implements Spec { read = fn; }
class Derived extends Base implements Spec {}"""
                    findings, stats = self.scan_targets("typescript", "source", (), (provider, other, code), "")
                    self.assertEqual(stats["k2_checked"], 2)
                    bad = "type" in other and module != "example-0"
                    self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                          [("K2", name + " conforms to Spec") for name in
                                           ("Direct", "Derived")] if bad else [])

    def test_typescript_qualified_superclass_values_supply_inherited_members(self):
        for registry in ("const Registry = { Parent: Base };", "class Registry { static Parent = Base; }",
                         "namespace Registry { export const Parent = Base; }"):
            with self.subTest(registry=registry):
                code = f"""interface Spec {{ read(): void; }}
class Base {{ read() {{}} static run() {{}} }}
{registry}
class Good extends Registry.Parent implements Spec {{}}
class Static implements Spec {{ read = Good.run; }}
class Bad extends Registry.Absent implements Spec {{}}
type Query = typeof Good.run;"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 3)
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", "Registry.Absent"), ("K2", "Bad")])

    def test_typescript_class_members_preserve_instance_and_static_methods(self):
        for registry in ("const Registry = { Parent: class { read() {} static run() {} } };",
                         "class Registry { static Parent = class Inner { read() {} static run() {} }; }"):
            with self.subTest(registry=registry):
                code = registry + """
interface Spec { read(): void; }
class Good extends Registry.Parent implements Spec {}
class Direct implements Spec { read = Registry.Parent.run; }
class Inherited implements Spec { read = Good.run; }
class Bad implements Spec { read = Registry.Parent.read; }
type Query = typeof Registry.Parent.run | typeof Good.run | typeof Registry.Parent.read;"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 4)
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K1", "Registry.Parent.read", "typeof"),
                                       ("K2", "read", "Bad conforms to Spec")])

    def test_typescript_superclasses_follow_inherited_static_aliases_until_overridden(self):
        code = """interface Spec { read(): void; }
class Base { read() {} static run() {} }
class Other {}
class Owner { static Parent = Base; }
class Registry extends Owner {}
class Override extends Registry { static Parent = Other; }
class Good extends Registry.Parent implements Spec {}
class Bad extends Override.Parent implements Spec {}
type Query = typeof Registry.Parent | typeof Good.run | typeof Bad.run;"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 2)
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                              [("K1", "Bad.run"), ("K2", "Bad")])

    def test_typescript_superclass_alias_can_recur_in_a_member_path(self):
        code = """class Root { static Self = Root; static run() {} }
class Child extends Root.Self {}
interface Spec { read(): void; }
class Good implements Spec { read = Child.Self.run; }
class Bad implements Spec { read = Child.Self.absent; }
class Loop extends Loop.Self {}
type Query = typeof Child.Self.run | typeof Child.Self.Self.run | typeof Child.Self.absent;"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 2)
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K1", "Child.Self.absent", "typeof"), ("K1", "Loop.Self", "heritage"),
                               ("K2", "read", "Bad conforms to Spec")])

    def test_typescript_assigned_class_expressions_expose_only_static_members(self):
        for name in ("Inner", "inner", ""):
            with self.subTest(name=name):
                code = f"""const Holder = class {name} {{ static read() {{}} write() {{}} }};
interface Spec {{ read(): void; }}
class Good implements Spec {{ read = Holder.read; }}
class Bad implements Spec {{ read = Holder.write; }}
class Derived extends Holder implements Spec {{ read = Derived.read; }}
type Query = typeof Holder.read | typeof Holder.write;
let outside: Inner;"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 3)
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", "Inner"), ("K1", "Holder.write"), ("K2", "read")])
        code = """const Holder = class Inner { static run() {} static read = Inner.run; };
interface Spec { read(): void; }
class Good implements Spec { read = Holder.read; }"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(findings, [])

    def test_typescript_mixed_namespace_candidates_require_callable_agreement(self):
        namespace = "export namespace Holder { export function read() {} }"
        for other in ("export const Holder = { read: 1 };", "export class Holder { static read = 1; }",
                      "export const Holder = { read() {} };", "export class Holder { static read() {} }"):
            for order in ((namespace, other), (other, namespace)):
                for module in ("generated", "example-0", "example-1"):
                    with self.subTest(order=order, module=module):
                        code = f'import {{ Holder }} from "./{module}";' + """
interface Spec { read(): void; }
class Item implements Spec { read = Holder.read; }
type Query = typeof Holder.read;"""
                        findings, _ = self.scan_targets("typescript", "source", (), (*order, code), "")
                        bad = "1" in other and module != f"example-{order.index(namespace)}"
                        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "read")] if bad else [])

    def test_typescript_type_only_namespace_members_disagree_with_callable_providers(self):
        provider = "export namespace Api { export function Run() {} }"
        for member in ("export type Run = number;", "export interface Run {}", "export function Run() {}"):
            other = f"export namespace Api {{ export const tag = 0; {member} }}"
            for module in ("example-0", "example-1", "generated"):
                with self.subTest(member=member, module=module):
                    code = f'import {{ Api }} from "./{module}";' + """
interface Spec { read(): void; }
class Reader implements Spec { read = Api.Run; }"""
                    findings, stats = self.scan_targets("typescript", "source", (), (provider, other, code), "")
                    self.assertEqual(stats["k2_checked"], 1)
                    valid = module == "example-0" or "function" in member
                    self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                     [] if valid else [("K2", "read")])

    def test_typescript_merged_type_members_leave_static_values_visible(self):
        for child in ("type Run = number;", "interface Run {}"):
            with self.subTest(child=child):
                code = f"""class Base {{ read() {{}} }}
class Api {{ static Run() {{}} static Parent = Base; }}
namespace Api {{ export {child} export type Parent = number; export interface OnlyType {{}} }}
interface Spec {{ read(): void; }}
class Direct implements Spec {{ read = Api.Run; }}
class Derived extends Api.Parent implements Spec {{}}
class Bad implements Spec {{ read = Api.OnlyType; }}
class Invalid extends Api.OnlyType {{}}
type Choices = Api.Run | Api.Parent | Api.OnlyType;
type Query = typeof Api.Run | typeof Api.OnlyType;"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 3)
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K1", "Api.OnlyType", "typeof"), ("K1", "Api.OnlyType", "heritage"),
                                       ("K2", "read", "Bad conforms to Spec")])

    def test_typescript_call_signatures_agree_per_inherited_reference(self):
        good = "export interface Base { (): void; }"
        other = "export interface Base { size: number; }"
        for order in ((good, other), (other, good), (good, good)):
            for module in ("generated", "example-0", "example-1"):
                with self.subTest(order=order, module=module):
                    code = f'import {{ Base }} from "./{module}";' + """
type Alias = Base;
interface Mid extends Alias {}
interface Child extends Mid {}
interface Callable { (): void; }
interface Both extends Mid, Callable {}
interface Spec { read(): void; }
class Impl implements Spec { read!: Child; }
class Good implements Spec { read!: Both; }"""
                    findings, stats = self.scan_targets("typescript", "source", (), (*order, code), "")
                    self.assertEqual(stats["k2_checked"], 2)
                    selected = order if module == "generated" else (order[int(module[-1])],)
                    self.assertEqual([(f["kind"], f["context"]) for f in findings],
                                     [("K2", "Impl conforms to Spec")] if other in selected else [])

    def test_typescript_nearest_namespace_value_precedes_outer_variables(self):
        for outer, inner, bad in (("read() {}", "read = 1;", "Lib.Item"),
                                  ("read: 1", "read() {}", "Outside")):
            with self.subTest(outer=outer):
                code = f"""const Holder = {{ {outer} }};
interface Spec {{ read(): void; }}
namespace Lib {{
    export class Holder {{ static {inner} }}
    const {{ Factory }} = {{ Factory: () => 1 }};
    if (true) {{ var Helper = () => 2; }}
    function Build() {{ return Factory() + Helper(); }}
    Build();
    class Item implements Spec {{ read = Holder.read; }}
    function run() {{
        const Holder = {{ read() {{}} }};
        class Local implements Spec {{ read = Holder.read; }}
    }}
}}
class Outside implements Spec {{ read = Holder.read; }}"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 3)
                self.assertEqual([(f["kind"], f["context"]) for f in findings], [("K2", bad + " conforms to Spec")])

    def test_typescript_property_arrows_own_only_their_parameter(self):
        code = """function fn() {}
interface Spec { read(): void; }
const Obj = {
    run: Factory => Factory(),
    asyncRun: async Factory => Factory(),
    parens: (Factory) => Factory(),
    check: fn => { class Bad implements Spec { read = fn; } },
    other: () => Factory()
};
class Outside implements Spec { read = fn; }
const show = (value: number): Missing =>
    Missing();"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K1", "Factory", "call"), ("K2", "read", "Bad conforms to Spec"),
                               ("K1", "Missing", "type"), ("K1", "Missing", "call")])

    def test_typescript_parameters_cover_defaults_and_return_queries(self):
        for head, arrow, tail in (("function run", "", ""), ("class Demo { run", "", "}"),
                                  ("const Obj = { run", "", "};"), ("const run = ", " =>", ";")):
            with self.subTest(head=head):
                code = (head + "(Factory: () => number, value = Factory()): typeof Factory" + arrow
                        + " { return Factory; }" + tail + "\nFactory();")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings], [("K1", "Factory", 3)])
        code = """declare function show(Factory: () => number): typeof Factory;
interface Demo { show(Factory: () => number): typeof Factory; }
type Outside = typeof Factory;"""
        self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("Factory", 2, "typeof")])

    def test_typescript_binding_patterns_own_the_local_spelling(self):
        code = "const {Project}Api = create(); const {Factory} = source;"
        self.assertEqual(check_config._decl_normalize_placeholders(code, typescript=True),
                         ("const PlaceholderApi = create(); const {Factory} = source;", 1))
        for pattern, annotation, value in (
            ("{ Factory }", "{ Factory: () => number }", "{ Factory: () => 1 }"),
            ("{Factory}", "{ Factory: () => number }", "{ Factory: () => 1 }"),
            ("{ run: Factory }", "{ run: () => number }", "{ run: () => 1 }"),
            ("{ nested: { run: Factory } }", "{ nested: { run: () => number } }", "{ nested: { run() {} } }"),
            ("[Factory]", "[() => number]", "[() => 1]"),
        ):
            with self.subTest(pattern=pattern):
                code = f"""interface Spec {{ read(): void; }}
function apply({pattern}: {annotation}) {{
    class Good implements Spec {{ read = Factory; }}
    return Factory();
}}
function build() {{
    const {pattern} = {value};
    class Local implements Spec {{ read = Factory; }}
    return Factory();
}}
Factory();"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 2)
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings], [("K1", "Factory", 12)])

    def test_typescript_destructuring_shadows_outer_callable_evidence(self):
        code = """function fn() {}
interface Spec { read(): void; }
function apply({ run: fn }: { run: number }) {
    class Param implements Spec { read = fn; }
}
const run = ({ fn }: { fn: number }) => {
    class Arrow implements Spec { read = fn; }
};
function build() {
    const { run: fn } = { run: 1 };
    class Local implements Spec { read = fn; }
}
const Holder = { run() {} };
const { run: Factory } = Holder;
class Direct implements Spec { read = Factory; }
class Outside implements Spec { read = fn; }"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 5)
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K2", name + " conforms to Spec") for name in ("Param", "Arrow", "Local")])

    def test_typescript_expression_names_are_private_but_recursive(self):
        code = """interface Spec { read(): void; }
const Holder = class Inner implements Spec {
    static run() {}
    read = Inner.run;
    clone(): Inner { return new Inner(); }
};
const rec = function Factory(n = 1) { return n ? Factory(n - 1) : 42; };
let invalid: Inner;
Factory();
export default class Named {}
let valid: Named;"""
        findings, stats = self.scan_targets("typescript", "source", (), (code, "let other: Inner;"), "")
        self.assertEqual(stats["k2_checked"], 1)
        self.assertCountEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                              [("K1", "Inner", 9), ("K1", "Factory", 10), ("K1", "Inner", 2)])

    def test_typescript_var_stops_at_the_function_boundary(self):
        for head, tail in (("function make()", ""), ("class Host { run()", "}"),
                           ("const obj = { run()", "};"), ("const make = () =>", ";")):
            with self.subTest(head=head):
                code = f"""function fn() {{}}
interface Spec {{ read(): void; }}
{head} {{
    if (true) {{ var Factory = () => 42, fn = 0; const Hidden = 1; }}
    class Local implements Spec {{ read = fn; }}
    Hidden();
    return Factory();
}}{tail}
class Outside implements Spec {{ read = fn; }}
Factory();"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 2)
                self.assertCountEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                      [("K2", "read", 6), ("K1", "Hidden", 7), ("K1", "Factory", 11)])

    def test_typescript_var_and_parameters_stay_inside_special_methods(self):
        for owner, method in (("class Host", "*run"), ("class Host", "#run"), ("class Host", "[key]"),
                              ("class Host", "static async *[key]"), ("const obj =", "*run")):
            with self.subTest(owner=owner, method=method):
                code = f"""{owner} {{
    {method}(Param) {{
        if (true) {{ var Factory = () => Param(); }}
        Factory();
    }}
}};
Factory();
Param();"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["name"], f["line"]) for f in findings], [("Factory", 8), ("Param", 9)])

    def test_typescript_numeric_and_decorated_methods_isolate_parameters_and_vars(self):
        for head in ("0", "static 1", "@dec run", "@lib.dec(1) static run"):
            with self.subTest(head=head):
                code = f"""function fn() {{}}
interface Spec {{ read(): void; }}
class Host {{
    {head}(Param) {{
        var fn = 0, Factory = () => Param();
        Factory();
    }}
}}
class Good implements Spec {{ read = fn; }}
Factory();
Param();"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 1)
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K1", "Factory", 11), ("K1", "Param", 12)])

    def test_typescript_numeric_literal_keys_match_by_property_name(self):
        for required, provided in (("0", "[0]"), ("0", '"0"'), ('"0"', "0x0"), ("[0]", "0.0"), ("0.0", '"0"'),
                                   ("0b1010", "[1_0]"), ('"0.5"', ".5"), ("[(0)]", '"0"'), ("[-1]", '"-1"'),
                                   ('"-1"', "[-1]"), ("[+1]", "1"), ("[(-0)]", "0"), ("[-(0xA)]", '[("-10")]')):
            with self.subTest(required=required, provided=provided):
                code = f"""interface Spec {{ {required}(): void; }}
class Good implements Spec {{ {provided}() {{}} }}
class Holder {{ static {provided}() {{}} }}
const obj = {{ {required}() {{}} }};
class ViaClass implements Spec {{ {required} = Holder[{required.strip('[]')}]; }}
class ViaObject implements Spec {{ {provided} = obj[{provided.strip('[]')}]; }}
class Wrong implements Spec {{ "00"() {{}} }}
class Data implements Spec {{ {provided} = 1; }}"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 5)
                self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                                      [("K2", name + " conforms to Spec") for name in ("Wrong", "Data")])

    def test_typescript_inline_decorator_expressions_preserve_method_scope(self):
        for decorator in ("@(dec())", "@dec.bind(null)", "@lib.dec().bind(null)", "@(dec()) @dec()"):
            with self.subTest(decorator=decorator):
                code = f"""function dec() {{ return () => {{}}; }}
interface Spec {{ run(): void; }}
class Host implements Spec {{
    {decorator} run(Param) {{
        var Factory = () => Param();
        Factory();
    }}
}}
Factory();
Param();"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 1)
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K1", "Factory", 10), ("K1", "Param", 11)])

    def test_typescript_loop_head_bindings_end_with_the_statement(self):
        for header in ("const fn of [0]", "let fn = 0; fn < 1; fn++", "const fn in obj"):
            with self.subTest(header=header):
                code = f"""function fn() {{}}
interface Spec {{ read(): void; }}
for ({header}) {{
    class Inside implements Spec {{ read = fn; }}
}}
class Outside implements Spec {{ read = fn; }}
for (let Factory = () => 1; Factory(); ) Factory();
Factory();
for (const Local of []) {{ Local(); }}
Local();
for (var Shared of []) {{}} Shared();"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 2)
                self.assertCountEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                      [("K2", "read", 5), ("K1", "Factory", 9), ("K1", "Local", 11)])
        for body in ("if (ok) Factory(); else Factory();", "try { Factory(); } catch {}",
                     "for await (const item of stream) { Factory(); }", "do Factory(); while (ok);"):
            with self.subTest(body=body):
                code = f"for (const Factory of []) {body} Factory();"
                self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("Factory", 0, "call")])

    def test_typescript_loop_declarators_continue_after_keyword_properties(self):
        for access in (".of", ".in", "?.of", "?.in"):
            with self.subTest(access=access):
                code = f"""const obj = {{ of: 1, in: 1 }};
for (let i = obj{access}, Factory = () => 1; i; --i) {{
    Factory();
}}
Factory();"""
                self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("Factory", 4, "call")])

    def test_typescript_loop_initializers_can_reference_of(self):
        for expr in ("of()", "of", "of + 1"):
            with self.subTest(expr=expr):
                value = "() => 1" if expr == "of()" else "1"
                code = f"""const of = {value};
for (let i = {expr}, Factory = () => 1; i; --i) Factory();
Factory();
for (const Local of [of]) Local();
Local();"""
                self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                 [("Factory", 2, "call"), ("Local", 4, "call")])

    def test_typescript_do_while_terminator_keeps_else_inside_the_loop(self):
        for terminator in (";", ""):
            with self.subTest(terminator=terminator):
                code = f"""for (const Factory of [() => 1])
    if (false) do Factory(); while (false){terminator}
    else Factory();
Factory();"""
                self.assertEqual(check_config._decl_type_uses(code, "typescript"), [("Factory", 3, "call")])

    def test_typescript_catch_parameters_shadow_only_in_the_handler(self):
        for annotation in ("", ": any"):
            with self.subTest(annotation=annotation):
                code = f"""function fn() {{}}
interface Spec {{ read(): void; }}
try {{ throw 1; }} catch (Fault{annotation}) {{ Fault.toString(); }}
Fault.toString();
try {{ throw 1; }} catch (fn{annotation}) {{
    class Inside implements Spec {{ read = fn; }}
}}
class Outside implements Spec {{ read = fn; }}"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 2)
                self.assertCountEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                      [("K1", "Fault", 5), ("K2", "read", 7)])

    def test_typescript_computed_bindings_do_not_infer_a_dynamic_key(self):
        code = """const key = "read";
function fn() {}
interface Spec { read(): void; }
function run() {
    const { [key]: Factory, [key]: fn, ["read"]: known } = { read() {} };
    Factory();
    class Unknown implements Spec { read = fn; }
    class Known implements Spec { read = known; }
}
Factory();
class Outside implements Spec { read = fn; }"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 3)
        self.assertCountEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                              [("K1", "Factory", 11), ("K2", "read", 8)])

    def test_typescript_object_rest_keeps_only_unselected_member_paths(self):
        code = """const { extra, removed: alias, ...Rest } = {
    extra: 1, read() {}, removed: { run() {} }, nested: { run() {} }
};
interface Spec { read(): void; }
class Good implements Spec { read = Rest.read; }
class Nested implements Spec { read = Rest.nested.run; }
class Bad implements Spec { read = Rest.removed.run; }
type Query = typeof Rest.read | typeof Rest.extra | typeof Rest.removed.run;"""
        findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual(stats["k2_checked"], 3)
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                              [("K1", "Rest.extra"), ("K1", "Rest.removed.run"), ("K2", "read")])

    def test_typescript_object_rest_follows_source_aliases_and_excludes_selected_keys(self):
        for source in ("Original", "Alias"):
            with self.subTest(source=source):
                code = f"""const Original = {{
    extra: 1, read() {{}}, removed: {{ run() {{}} }}, nested: {{ run() {{}} }}
}};
const Alias = Original;
const {{ extra, removed: taken, ...Rest }} = {source};
interface Spec {{ read(): void; }}
class Good implements Spec {{ read = Rest.read; }}
class Nested implements Spec {{ read = Rest.nested.run; }}
class Bad implements Spec {{ read = Rest.removed.run; }}
type Query = typeof Rest.read | typeof Rest.extra | typeof Rest.removed.run | typeof Rest.absent;"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 3)
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", "Rest.extra"), ("K1", "Rest.removed.run"),
                                       ("K1", "Rest.absent"), ("K2", "read")])

    def test_typescript_object_rest_copies_only_own_enumerable_keys(self):
        for source in ("Original", "Alias", "Holder.value",
                       "class extends Base { static method() {} static field = () => 1; static nested = Original; }"):
            with self.subTest(source=source):
                code = f"""class Base {{ static inherited = () => 1; }}
class Original extends Base {{
    read() {{}}
    static method() {{}}
    static field = () => 1;
    static nested = Original;
}}
const Alias = Original, Holder = {{ value: Alias }};
const {{ ...Rest }} = {source};
interface Spec {{ read(): void; }}
class Own implements Spec {{ read = Rest.field; }}
class Nested implements Spec {{ read = Rest.nested.method; }}
class Method implements Spec {{ read = Rest.method; }}
class Inherited implements Spec {{ read = Rest.inherited; }}
class Invalid extends Rest implements Spec {{}}
type Query = typeof Rest.field | typeof Rest.nested.method | typeof Rest.method | typeof Rest.inherited;"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 5)
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K1", "Rest.method", "typeof"), ("K1", "Rest.inherited", "typeof"),
                                       ("K2", "read", "Method conforms to Spec"),
                                       ("K2", "read", "Inherited conforms to Spec"),
                                       ("K2", "Invalid", "Invalid conforms to Spec")])

    def test_typescript_computed_generics_end_with_their_method(self):
        code = """const Holder = { ["read"]<Value>(value: Value) { return value; } };
class Demo { static ["read"]<Value>(value: Value): Value { return value; } }
interface Spec { ["read"]<Value>(value: Value): Value; }
let invalid: Value;
const view = <Missing />;"""
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K1", "Value", "type"), ("K1", "Missing", "jsx")])

    def test_typescript_computed_literal_member_heads_match_literal_paths(self):
        for owner in ('const Holder = { ["read"]() {}, ["data"]: 1 };',
                      'class Holder { static ["read"]() {} static ["data"] = 1; }'):
            with self.subTest(owner=owner):
                code = owner + """
interface Spec { ["read"](): void; }
class Good implements Spec { read = Holder["read"]; }
class Literal implements Spec { ["read"]() {} }
class Bad implements Spec { read = Holder.data; }
type Query = typeof Holder.read | typeof Holder.data | typeof Holder.missing;"""
                findings, stats = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(stats["k2_checked"], 3)
                self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                      [("K1", "Holder.missing"), ("K2", "read")])

    def test_typescript_enum_keys_use_typescript_unicode_escapes(self):
        for key in (r"\u{52}ed", r"\u0052ed", "Red"):
            with self.subTest(key=key):
                content = ("code = '''enum Color { \"" + key + "\" }\n"
                           "type Shade = Color.Red | typeof Color.Red | Color.Blue;'''")
                findings, _ = self.scan_targets("typescript", "source", (), (content,), "", key=None)
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Color.Blue")])

    def test_typescript_constructor_paths_continue_after_grouping(self):
        for operand in ("(Lib).{}", "((Lib).{})", "(Lib.{}<string>)", "(Lib.{}!)"):
            with self.subTest(operand=operand):
                code = ("namespace Lib { export class Known<T> {} }\n"
                        f"new {operand.format('Known')}(); new {operand.format('Missing')}();")
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Lib.Missing", "ctor")])

    def test_nested_generic_constructor_types(self):
        for lang, declaration in (("kotlin", "class Container<T>"), ("swift", "struct Container<T> {}")):
            for arg in ("String", "Container<String>"):
                with self.subTest(lang=lang, arg=arg):
                    code = f"MissingType<{arg}>()\nContainer<{arg}>()"
                    findings, _ = self.scan_targets(lang, "source", (), (declaration, code), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", "MissingType", "ctor")])

    def test_static_receivers_allow_capitalized_and_escaped_members(self):
        for lang in ("kotlin", "swift", "typescript", "python"):
            calls = ["make()", "Make()", "作成()", "Écrire()"]
            if lang == "kotlin":
                calls += ["make<String>()", "`make`<String>()", "Make<String>()"]
            for call in calls:
                with self.subTest(lang=lang, call=call):
                    code = f"MissingType.{call}"
                    findings, _ = self.scan_targets(lang, "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", "MissingType", "receiver")])
        for lang, code in (("typescript", "import * as Lib from './lib'; Lib.Make(); class Good implements Lib.Reader {}"),
                           ("python", "import Lib\nLib.Make()\nimport a.b as Mod\nMod.Make()")):
            findings, _ = self.scan_targets(lang, "source", (), (code,), "")
            self.assertEqual(findings, [])

    def test_static_receivers_accept_combining_marks_only_inside_identifiers(self):
        for lang in ("typescript", "swift", "kotlin", "python"):
            for mark in ("\u0301", "\u093e"):
                with self.subTest(lang=lang, mark=mark):
                    code = (f"MissingType.E{mark}crire()\nother.E{mark}crire()\n"
                            f"obj. MissingType.E{mark}crire()\nMissingType.{mark}invalid()\n"
                            f"Missing{mark}Type.make()\ncafe{mark}OtherType.make()")
                    self.assertEqual(check_config._decl_type_uses(code, lang),
                                     [("MissingType", 0, "receiver"), (f"Missing{mark}Type", 4, "receiver")])

    def test_unicode_identifier_continuations_in_static_calls(self):
        for lang in ("python", "typescript"):
            chars = "\u203f\u00b7" + ("\u200c\u200d" if lang == "typescript" else "")
            for char in chars:
                with self.subTest(lang=lang, char=char):
                    code = (f"MissingType.a{char}b()\nobj.MissingType.a{char}b()\n"
                            f"prefix{char}Other.make()\nMissing{char}Type.make()")
                    self.assertEqual(check_config._decl_type_uses(code, lang),
                                     [("MissingType", 0, "receiver"), (f"Missing{char}Type", 3, "receiver")])

    def test_typescript_spread_does_not_qualify_calls(self):
        for gap in ("", " ", " /* gap */ ", "\n"):
            for call in ("MissingType.make()", "MissingType()"):
                with self.subTest(gap=gap, call=call):
                    code = f"const values = [...{gap}{call}];\nobj.{gap}{call};\nobj?.{gap}{call};"
                    context = "receiver" if "." in call else "call"
                    self.assertEqual(check_config._decl_type_uses(code, "typescript"),
                                     [("MissingType", gap.count("\n"), context)])

    def test_python_module_import_scopes_and_inline_suites(self):
        for head in ("def f():", "async def f():", "class Holder:"):
            for suite in (" import os, pathlib as Paths; Paths.Path()",
                          " import os, pathlib as Paths;",
                          "\n    import os, pathlib as Paths\n    Paths.Path()",
                          "\n    if True: import pathlib as Paths\n    Paths.Path()"):
                with self.subTest(head=head, suite=suite):
                    code = head + suite + "\nPaths.Path()"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("Paths", code.count("\n"), "receiver")])
        code = """if True: import pathlib as Paths
Paths.Path()
def outer():
    import sys as System
    def inner():
        System.exit()
        Paths.Path()
class Holder:
    import os as Local
    Local.getcwd()
    def method(self):
        Local.getcwd()
System.exit()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Local", 11, "receiver"), ("System", 12, "receiver")])

    def test_python_string_suites_end_before_module_imports(self):
        for head in ("class Holder:", "def f():"):
            for suite in (' "Documentation"', '\n    """Documentation\n    continued"""'):
                with self.subTest(head=head, suite=suite):
                    code = head + suite + "\nimport pathlib as Paths\nPaths.Path()\nMissingType.make()"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("MissingType", code.count("\n"), "receiver")])
        code = 'def f():  # comment\n    "Documentation"\n    import pathlib as Paths\nPaths.Path()'
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Paths", 3, "receiver")])

    def test_python_global_and_class_expression_import_scopes(self):
        code = """def load():
    global Paths
    import pathlib as Paths
load()
Paths.Path()
class Holder:
    import pathlib as Local
    build = lambda: Local.Path()
    items = [Local.Path() for _ in range(2)]
    valid = [Paths.Path() for _ in Local.Path()]
    more = {x for x in range(2) if Local.Path()}
    default = lambda value=Local.Path(): Paths.Path()
    é = (Local.Path() for _ in range(2))
    Local.Path()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Local", line, "receiver") for line in (7, 8, 10, 12)])

    def test_python_expression_bindings_and_outer_iterables(self):
        code = """class Holder:
    import pathlib as Paths
    build = lambda Paths=Paths: Paths.Path()
    items = [Paths.Path() for Paths in [Paths]]
    more = {Paths.Path() for Paths, _ in [(Paths, 0)] if Paths.Path()}
    invalid = lambda: Paths.Path()
    other = (Paths.Path() for _ in [Paths])
    nested = [p for p in [Paths] for q in Paths.Path()]
Holder.build()"""
        findings, _ = self.scan_targets("python", "source", (), (code,), "")
        self.assertEqual([(f["name"], f["line"], f["context"]) for f in findings],
                         [("Paths", line, "receiver") for line in (7, 8, 9)])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_quoted_generic_aliases_are_exported(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for setup, expression in (
            ("class Box[T]: pass", 'Box["Code"]'),
            ("class Box[T, U]: pass", 'Box[int, "Code"]'),
            ("import pathlib\nclass Box[T]: pass", "Box[pathlib.Path]"),
            ("import typing\nclass Box[T]: pass", "Box[typing.Optional[int]]"),
            ("class Registry:\n    class Box[T]: pass", 'Registry.Box["Code"]'),
            ("class Registry: Table = {}\nRegistry.Table = list", "Registry.Table[int]"),
            ("import typing", 'list["typing.Optional[int]"]'),
            ("import typing", 'typing.Optional["Code"]'),
        ):
            with self.subTest(expression=expression):
                provider = f"{setup}\nRecord = {expression}\nclass Code: pass"
                findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                self.assertEqual(findings, [])

    def test_python_quoted_arguments_on_imported_generics(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for setup, base in (
            ("import collections", "collections.UserList"),
            ("import example", "example.Box"),
            ("import example as model", "model.Box"),
            ("from .example import Box", "Box"),
            ("from . import Box as Container", "Container"),
            ("class Registry: Table = {}\nRegistry.Table = list", "Registry.Table"),
        ):
            with self.subTest(setup=setup):
                provider = f'{setup}\nRecord = {base}["Code"]\nclass Code: pass'
                snippets = ("class Box(list): pass", provider, consumer)
                findings, _ = self.scan_targets("python", "source", (), snippets, "")
                self.assertEqual(findings, [])

        for setup, base in (("import example", "example.Box"), ("from .example import Box", "Box")):
            with self.subTest(setup=setup):
                provider = f'{setup}\n{base} = {{"Code": 1}}\nRecord = {base}["Code"]'
                snippets = ("class Box(list): pass", provider, consumer)
                findings, _ = self.scan_targets("python", "source", (), snippets, "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "import")])

    def test_python_lowercase_imports_preserve_generic_arguments(self):
        allow = '[language.python.stdlib]\nreason = "Standard library"\nnames = ["UserList", "List"]'
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for setup in ("from collections import UserList as seq", "from typing import List as seq",
                      "from .mod import Box as seq"):
            for arg in ('"Code"', "Code"):
                with self.subTest(setup=setup, arg=arg):
                    provider = f"{setup}\nclass Code: pass\nRecord = seq[{arg}]"
                    snippets = ("class Box(list): pass", provider, consumer)
                    findings, _ = self.scan_targets("python", "source", (), snippets, "", allow)
                    self.assertEqual(findings, [])
            with self.subTest(setup=setup):
                code = f"{setup}\nseq[Missing]\nclass Missing: pass\nseq[Missing]\nseq = {{}}\nseq[Key]"
                snippets = ("class Box(list): pass", code)
                findings, _ = self.scan_targets("python", "source", (), snippets, "", allow)
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Missing", "type")])

    def test_python_typing_io_aliases_and_eager_arguments(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for setup, expression in (
            ("import typing", "typing.IO[str]"),
            ("import typing", 'typing.IO["str"]'),
            ("from typing import IO as seq", "seq[bytes]"),
            ("from typing import IO, AnyStr", "IO[AnyStr]"),
            ("from typing import BinaryIO, TextIO", "BinaryIO | TextIO"),
        ):
            with self.subTest(expression=expression):
                provider = f"{setup}\nRecord = {expression}"
                findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                self.assertEqual(findings, [])
        for setup, base in (("import typing", "typing.IO"), ("from typing import IO as seq", "seq")):
            with self.subTest(base=base):
                code = f"{setup}\nRecord = {base}[Missing]"
                findings, _ = self.scan_targets("python", "source", (), (code, consumer), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Missing", "type")])

    def test_python_uppercase_class_imports_use_template_declarations(self):
        for setup, base in (("from schema import API as seq", "seq"), ("import schema", "schema.API")):
            with self.subTest(base=base):
                provider = f'{setup}\nRecord = {base}[int]\nOther = {base}["str"]\n{base}[Missing]'
                snippets = (provider, "class API(list): pass", "Record()\nOther()")
                findings, _ = self.scan_targets("python", "source", (), snippets, "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Missing", "type")])
        for setup in ("from schema import FLAG as seq", "from subprocess import PIPE as seq"):
            with self.subTest(setup=setup):
                snippets = ("class PIPE(list): pass", f"{setup}\nRecord = seq[int]", "Record()")
                findings, _ = self.scan_targets("python", "source", (), snippets, "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_sibling_imports_preserve_module_paths(self):
        for imports in ("import xml.etree.ElementTree\nimport xml.dom", "import xml.etree.ElementTree\nimport xml",
                        "import xml.etree.ElementTree, xml.dom", "import xml.dom, xml.etree.ElementTree"):
            with self.subTest(imports=imports):
                code = f"{imports}\nRecord = xml.etree.ElementTree[int]\nxml.etree.ElementTree[Key]"
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_module_paths_follow_renamed_imports(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for root, submodule, base in (
            ("import xml as x", "import xml.etree.ElementTree", "x.etree.ElementTree"),
            ("import xml", "import xml.etree.ElementTree as tree", "xml.etree.ElementTree"),
            ("import xml.etree as x", "import xml.etree.ElementTree as tree", "x.ElementTree"),
            ("from xml import etree as x", "import xml.etree.ElementTree", "x.ElementTree"),
            ("import xml as x", "from xml.etree.ElementTree import parse", "x.etree.ElementTree"),
            ("from xml import etree as x", "from xml.etree.ElementTree import tostring as serialize",
             "x.ElementTree"),
            ("import xml", "from xml.etree.ElementTree.helpers import parse", "xml.etree.ElementTree"),
        ):
            for imports in ((root, submodule), (submodule, root)):
                with self.subTest(imports=imports):
                    provider = f"{imports[0]}\n{imports[1]}\nRecord = {base}[int]\n{base}[Key]"
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", "Record", "import")])
        self.assert_python_generic("import xml.etree.ElementTree\nimport other as x", "x.etree.ElementTree")
        self.assert_python_generic("import xml as x\nfrom xml.etree.ElementTree import parse",
                                   "x.etree.ElementTree.Element")
        self.assert_python_generic("import xml as x\nfrom .xml.etree.ElementTree import parse",
                                   "x.etree.ElementTree")

    def test_python_from_import_distinguishes_established_submodules_from_types(self):
        member = "from xml.etree import ElementTree as et, MissingType"
        for evidence in ("from xml.etree.ElementTree import parse", "import xml.etree.ElementTree as tree"):
            for imports in ((member, evidence), (evidence, member)):
                with self.subTest(imports=imports):
                    code = "\n".join((*imports, "et.parse(path)", "from other import ElementTree"))
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("MissingType", imports.index(member), "import"),
                                      ("ElementTree", 3, "import")])

    def test_python_relative_submodules_require_matching_depth_and_path(self):
        for parent, source in ((".", ".WidgetTools"), ("..tools", "..tools.WidgetTools.helpers")):
            member = f"from {parent} import WidgetTools as wt"
            evidence = f"from {source} import parse"
            for imports in ((member, evidence), (evidence, member)):
                with self.subTest(imports=imports):
                    code = "\n".join((*imports, "wt.parse(path)"))
                    self.assertEqual(check_config._decl_type_uses(code, "python"), [])
        for parent in ("tools", "..tools", ".other"):
            with self.subTest(parent=parent):
                code = f"from .tools.WidgetTools import parse\nfrom {parent} import WidgetTools as wt"
                self.assertEqual(check_config._decl_type_uses(code, "python"), [("WidgetTools", 1, "import")])

    def test_python_module_writes_follow_import_paths(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for setup, write, read in (
            ("import types as a, types as b", "a", "b"),
            ("import xml.etree as e", "e", "e"),
            ("import xml.etree as e\nimport xml", "xml.etree", "e"),
            ("import xml.etree as e\nimport xml", "e", "xml.etree"),
            ("from xml import etree as e\nfrom xml.etree.ElementTree import parse\nimport xml", "xml.etree", "e"),
            ("from xml import etree as first, etree as second", "first", "second"),
            ("from . import etree as first, etree as second", "first", "second"),
            ("from ..xml import etree as first\nfrom ..xml import etree as second", "first", "second"),
            ("from . import xml\nfrom .xml import etree as e\nfrom .xml.etree import parse", "xml.etree", "e"),
        ):
            for member, replacement in (("Box", "{int: 1}"), ("box", "list")):
                with self.subTest(setup=setup, write=write, member=member):
                    provider = (f"{setup}\n{write}.{member} = {replacement}\n"
                                f"Record = {read}.{member}[int]\n{read}.{member}[Missing]")
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                    expected = ("Missing", "type") if replacement == "list" else ("Record", "import")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", *expected)])
        self.assert_python_generic("import types as a, other as b\na.Box = {}", "b.Box")

    def test_python_imported_member_writes_stay_with_their_origin(self):
        for parent in ("xml", "..xml", ".other"):
            setup = f"from .xml import etree as a\nfrom {parent} import etree as b\na.Box = {{}}"
            self.assert_python_generic(setup, "b.Box")

    def test_python_relative_direct_import_captures_current_member(self):
        code = """from . import widgets as w
from .widgets import box as before
w.box = list
from .widgets import box as after
w.box = {}
before[BeforeKey]
after[MissingType]
w.box[CurrentKey]"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("MissingType", 6, "type")])

    def test_python_module_writes_survive_later_submodule_imports(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for receiver in ("e", "other", "xml.etree"):
            for member, replacement in (("Box", "{int: 1}"), ("box", "list")):
                with self.subTest(receiver=receiver, member=member):
                    provider = ("from xml import etree as e\n"
                                f"e.{member} = {replacement}\n"
                                "from xml.etree.ElementTree import parse\n"
                                "from xml import etree as other\nimport xml\n"
                                f"Record = {receiver}.{member}[int]")
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if replacement == "list" else [("K1", "Record", "import")])

    def test_python_typing_replacements_follow_module_aliases(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for member, statement in (("NewType", 'Record = b.NewType("Record", MissingBase)'),
                                  ("TypeAlias", "Record: b.TypeAlias = MissingBase")):
            for module in ("typing", "typing_extensions"):
                with self.subTest(member=member, module=module):
                    provider = (f"import typing as a\ndef factory(name, value): return value\n"
                                f"a.{member} = factory\nimport {module} as b\n{statement}")
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                    expected = ("Record", "import") if module == "typing" else ("MissingBase", "type")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", *expected)])

    def test_python_direct_import_captures_current_module_member(self):
        code = """import typing as t
from typing import NewType as original
t.NewType = factory
from typing import NewType as replacement
Record = original("Record", int)
Other = replacement("Other", MissingBase)"""
        allow = '[language.python.stdlib]\nreason = "Typing factory"\nnames = ["NewType"]'
        consumer = "from schema import Record, Other"
        findings, _ = self.scan_targets("python", "source", (), (code, consumer), "", allow)
        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                         [("K1", "Other", "import")])

    def test_python_imported_constants_and_modules_are_values(self):
        for setup, expression in (
            ("from subprocess import PIPE as flag", "flag | flag"),
            ("from subprocess import STDOUT as Flag", "Flag | Flag"),
            ("from subprocess import DEVNULL", "DEVNULL | DEVNULL"),
            ("from subprocess import PIPE\nFlag = PIPE", "Flag | Flag"),
            ("import subprocess", "subprocess.PIPE | subprocess.PIPE"),
            ("import xml.etree.ElementTree as seq", "seq[int]"),
            ("import xml.etree.ElementTree as Seq", "Seq[int]"),
            ("import xml.etree.ElementTree", "xml.etree.ElementTree[int]"),
            ("import pathlib as Paths", "Paths | Paths"),
        ):
            with self.subTest(setup=setup):
                code = f"{setup}\nRecord = {expression}"
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def assert_python_generic(self, setup, base):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for arg in ("Code", '"Code"'):
            with self.subTest(setup=setup, base=base, arg=arg):
                provider = f"{setup}\nclass Code: pass\nRecord = {base}[{arg}]"
                findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                self.assertEqual(findings, [])
        with self.subTest(setup=setup, base=base):
            code = f"{setup}\n{base}[Missing]\nclass Missing: pass\n{base}[Missing]"
            findings, _ = self.scan_targets("python", "source", (), (code,), "")
            self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                             [("K1", "Missing", "type")])

    def test_python_lowercase_standard_library_generics(self):
        for module, name in (("collections", "deque"), ("collections", "defaultdict"), ("weakref", "ref")):
            self.assert_python_generic(f"from {module} import {name}", name)
            self.assert_python_generic(f"from {module} import {name} as seq", "seq")
            self.assert_python_generic(f"import {module}", f"{module}.{name}")
            self.assert_python_generic(f"import {module} as lib", f"lib.{name}")
        for setup in ("import example as lib", "import collections as lib\nlib.deque = {}"):
            with self.subTest(setup=setup):
                self.assertEqual(check_config._decl_type_uses(f"{setup}\nlib.deque[Key]", "python"), [])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_lowercase_declared_generics(self):
        self.assert_python_generic("type seq[T] = list[T]", "seq")
        self.assert_python_generic("class seq[T]: pass", "seq")
        self.assert_python_generic("from collections import deque\nclass Registry: make = deque", "Registry.make")
        self.assert_python_generic("import collections\nclass Registry: make = collections.deque", "Registry.make")
        for member in ("make = Box", "class make[U]: pass", "type make[U] = list[U]"):
            setup = f"class Box[T]: pass\nclass Registry[T]:\n    {member}"
            self.assert_python_generic(setup, "Registry[int].make")
        provider = "class Box(dict): pass\nclass Registry: make = Box()\nRecord = Registry.make[int]"
        findings, _ = self.scan_targets("python", "source", (), (provider, "Record()"), "")
        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                         [("K1", "Record", "ctor")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_assigned_specializations_preserve_table_bindings(self):
        for table, arg in (("{int: 1}", "int"), ("list", '"Code"')):
            for alias in ("Specialized", "other"):
                with self.subTest(table=table, alias=alias):
                    code = (f"class Registry[T]: Table = {table}\nclass Code: pass\n"
                            f"Specialized = Registry[int]\nother = Specialized\nRecord = {alias}.Table[{arg}]")
                    findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if table == "list" else [("K1", "Record", "ctor")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_explicit_specializations_preserve_table_bindings(self):
        allow = '[target.source.stdlib]\nreason = "Typing marker"\nnames = ["TypeAlias"]'
        for setup, marker in (("from typing import TypeAlias", "TypeAlias"), ("import typing as t", "t.TypeAlias")):
            for table, arg in (("{int: 1}", "int"), ("list", '"Code"')):
                with self.subTest(marker=marker, table=table):
                    code = (f"{setup}\nclass Registry[T]: Table = {table}\nclass Code: pass\n"
                            f"Specialized: {marker} = Registry[int]\nRecord = Specialized.Table[{arg}]")
                    snippets = (code, "Specialized()\nRecord()")
                    findings, _ = self.scan_targets("python", "source", (), snippets, "", allow)
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if table == "list" else [("K1", "Record", "ctor")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_chained_type_aliases_keep_specialized_members(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for first in ("Specialized: t.TypeAlias", "type Specialized"):
            for second in ("Alias", "Alias: t.TypeAlias", "type Alias"):
                for table, arg in (("{int: 1}", "int"), ("list", '"Code"')):
                    with self.subTest(first=first, second=second, table=table):
                        provider = (f"import typing as t\nclass Registry[T]: Table = {table}\nclass Code: pass\n"
                                    f"{first} = Registry[int]\n{second} = Specialized\nRecord = Alias.Table[{arg}]")
                        findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                         [] if table == "list" else [("K1", "Record", "import")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_nested_class_writes_update_static_members(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for original, replacement in (("{int: 1}", "list"), ("list", "{int: 1}")):
            for base in ("Outer.Registry", "Outer.Registry[int]", "Nested"):
                with self.subTest(replacement=replacement, base=base):
                    provider = (f"class Outer:\n    class Registry[T]: Table = {original}\n"
                                f"Nested = Outer.Registry\nOuter.Registry.Table = {replacement}\n"
                                f"Record = {base}.Table[int]\n{base}.Table[Missing]")
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                    expected = ("Missing", "type") if replacement == "list" else ("Record", "import")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", *expected)])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_specializations_share_live_class_members(self):
        for original, replacement in (("{int: 1}", "list"), ("list", "{int: 1}")):
            update = f"Registry.Table = {replacement}"
            specialize = "Specialized = Registry[int]"
            for before in (True, False):
                with self.subTest(original=original, before=before):
                    first, second = (update, specialize) if before else (specialize, update)
                    code = (f"class Registry[T]: Table = {original}\n{first}\n{second}\n"
                            "other = Specialized\nRecord = Specialized.Table[int]\nMore = other.Table[int]")
                    findings, _ = self.scan_targets("python", "source", (), (code, "Record()\nMore()"), "")
                    missing = [("K1", "Record", "ctor"), ("K1", "More", "ctor")]
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if replacement == "list" else missing)
            with self.subTest(original=original, scope="local"):
                code = (f"class Registry[T]: Table = {original}\n{update}\n"
                        f"def check():\n    {specialize}\n    Specialized.Table[Missing]\ncheck()")
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Missing", 4, "type")] if replacement == "list" else [])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_parameterized_classes_preserve_table_bindings(self):
        for table, arg in (("{int: 1}", "int"), ("list", '"Code"')):
            with self.subTest(table=table):
                code = f"class Registry[T]: Table = {table}\nclass Code: pass\nRecord = Registry[int].Table[{arg}]"
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [] if table == "list" else [("K1", "Record", "ctor")])

    def test_python_dictionary_operations_do_not_export_types(self):
        for provider in (
            'Table = lookup()\nRecord = Table["k"]',
            'Table = lookup()\nRecord = Table["Code"]',
            'Table = lookup()\nRecord = Table["not a type"]',
            'Table = {int: 1}\nRecord = Table["Key"]',
            "Left = dict()\nRight = dict()\nRecord = Left | Right",
            "Table = dict({int: 1})\nRecord = Table[int]",
            'from builtins import dict as make\nTable = make()\nRecord = Table["Key"]',
            "import builtins\nTable = builtins.dict()\nRecord = Table[int]",
            'Left = {"Key": 1}\nRight = {}\nBoth = Left | Right\nRecord = Both["Key"]',
            'Table = dict.fromkeys(["Code"], 1)\nRecord = Table["Code"]',
            'Table = {"Code": 1}.copy()\nRecord = Table["Code"]',
            'Table = dict.fromkeys([int], 1)\nRecord = Table[int]',
            'Table = {int: 1}.copy()\nRecord = Table[int]',
            'class Registry: Table = {"Key": 1}\nRecord = Registry.Table["Key"]',
            'class Registry: Table = {int: 1}\nRecord = Registry.Table[int]',
            'class Registry: Table = dict()\nr = Registry()\nRecord = r.Table[int]',
            'class Registry: pass\nr = Registry()\nr.Table = {int: 1}\nRecord = r.Table[int]',
            'class Registry: Flags = 1\nRecord = Registry.Flags | int',
        ):
            with self.subTest(provider=provider):
                findings, _ = self.scan_targets("python", "source", (), (provider, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_builtin_values_do_not_export_union_types(self):
        for value in ("set()", "frozenset()", "int(1)", "list()", "tuple()", "str()", "bytes()",
                      "bytearray()", "bool()", "float()", "complex()", "range(0)", "builtins.int(2)", "make()"):
            with self.subTest(value=value):
                code = (f"import builtins\nfrom builtins import set as make\nLeft = {value}\n"
                        f"Right = {value}\nRecord = Left | Right")
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_intermediate_unions_preserve_value_and_type_bindings(self):
        for value in ("set()", "frozenset()", "int(1)", "list[int]"):
            with self.subTest(value=value):
                code = f"Left = {value}\nRight = {value}\nBoth = Left | Right\nRecord = Both | Both"
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [] if value == "list[int]" else [("K1", "Record", "ctor")])

    def test_python_set_literal_unions_remain_values(self):
        for right in ("{2}", "set()", "frozenset()"):
            for expression in ("Left | Right", "{1} | Right", f"{{1}} | {right}"):
                with self.subTest(right=right, expression=expression):
                    code = f"Left = {{1}}\nRight = {right}\nBoth = {expression}\nRecord = Both | Both"
                    findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", "Record", "ctor")])

    def test_python_named_set_operations_remain_values(self):
        for op in ("&", "-", "^", "|"):
            with self.subTest(op=op):
                code = f"Left = {{1}}\nRight = {{2}}\nBoth = Left {op} Right\nRecord = Both | Both"
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_unary_operations_preserve_value_origins(self):
        for expression in ("-(1 << 2)", "~(1 << 2)", "-(-1)", "-Base", "+int(2)"):
            with self.subTest(expression=expression):
                code = f"Base = 2\nMask = {expression}\nRecord = Mask | Mask"
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_numeric_expressions_remain_values(self):
        for expression in ("-1", "+1", "~1", "1 << 2", "1 + 2", "(Base >> 1) & 3", "int(2) ** 3"):
            with self.subTest(expression=expression):
                code = f"Base = -8\nMask = {expression}\nRecord = Mask | Mask"
                findings, _ = self.scan_targets("python", "source", (), (code, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_renamed_builtin_generic_aliases_are_exported(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for expression in ("collect[int]", 'collect["Code"]', "mapping[str, int]"):
            with self.subTest(expression=expression):
                code = ("from builtins import list as collect, dict as mapping\n"
                        f"class Code: pass\nRecord = {expression}")
                findings, _ = self.scan_targets("python", "source", (), (code, consumer), "")
                self.assertEqual(findings, [])

    def test_python_implicit_aliases_check_eager_operands_and_bases(self):
        for expression in ("list[int] | Record", "Record | None", "Record[int]", "None | Record[int]",
                           "collect[int] | Record", "Record[pathlib.Path]", "Record[typing.Optional[int]]"):
            for before, after in (("", ""), ("", "Record = list[int]"), ("Record = list[int]", "")):
                with self.subTest(expression=expression, before=before, after=after):
                    code = ("from builtins import list as collect\nimport pathlib, typing\n"
                            f"{before}\nAlias = {expression}\n{after}")
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if before else [("K1", "Record", "type")])

    def test_python_generic_calls_check_the_base_at_the_call(self):
        for call, context in (("Record[int]()", "ctor"), ("Record[int].make()", "receiver")):
            for before, after in (("", ""), ("", "class Record: pass"), ("class Record: pass", "")):
                with self.subTest(call=call, before=before, after=after):
                    code = f"{before}\n{call}\n{after}"
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if before else [("K1", "Record", context)])

    def test_python_parameterized_member_calls_check_receiver_order(self):
        declaration = "class Record(list): make = list"
        for call in ("Record.make[int]()", "Record[int].make[str]()"):
            for before, after in (("", ""), ("", declaration), (declaration, ""), ("import example as Record", "")):
                with self.subTest(call=call, before=before, after=after):
                    code = f"{before}\n{call}\n{after}"
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if before else [("K1", "Record", "receiver")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_generic_member_calls_check_argument_order(self):
        for call in ("Record.make[Missing]()", "Record[int].make[Missing]()", "Record[Missing].make[str]()"):
            for before, after in (("", ""), ("", "class Missing: pass"), ("class Missing: pass", "")):
                with self.subTest(call=call, before=before, after=after):
                    code = f"class Record[T]: make = list\n{before}\n{call}\n{after}"
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if before else [("K1", "Missing", "type")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_nested_static_calls_check_root_order(self):
        declaration = "class Outer[T]:\n    class Inner[U]: make = list"
        for call in ("Outer.Inner.make[int]()", "Outer[int].Inner[str].make[int]()"):
            for before, after in (("", ""), ("", declaration), (declaration, "")):
                with self.subTest(call=call, before=before, after=after):
                    code = f"{before}\n{call}\n{after}"
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if before else [("K1", "Outer", "receiver")])

    def test_python_renamed_builtin_generics_check_eager_arguments(self):
        for before, after in (("", ""), ("", "Record = list[int]"), ("Record = list[int]", "")):
            with self.subTest(before=before, after=after):
                code = f"from builtins import list as collect\n{before}\ncollect[Record]([])\n{after}"
                findings, _ = self.scan_targets("python", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [] if before else [("K1", "Record", "type")])
        for code in ("from builtins import list as collect\ncollect = {}\ncollect[Record]",
                     "list = {}\nlist[Record]", "class Box: list = {}\nBox.list[Record]"):
            with self.subTest(code=code):
                self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    def test_python_qualified_generic_alias_arguments(self):
        for generic in ("List", "Optional", "Sequence"):
            code = f"""import typing
class Known: pass
Alias = typing.{generic}[MissingType]
Valid = typing.{generic}[Known]
Nested = typing.{generic}[typing.List[OtherType]]
"""
            with self.subTest(generic=generic):
                findings, _ = self.scan_targets("python", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                 [("K1", "MissingType"), ("K1", "OtherType")])

    def test_python_comprehension_targets_evaluate_receivers_and_indices(self):
        for target in ("arr[MissingType.make()]", "MissingType.make().field",
                       "(Value, arr[MissingType.make()])"):
            with self.subTest(target=target):
                code = f"""arr = {{}}
items = [1 for {target} in [1]]
valid = [Value.make() for Value in values for arr[Value.make()] in [1]]
outside = Value.make()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("MissingType", 1, "receiver"), ("Value", 3, "receiver")])

    def test_python_assignment_aliases_respect_class_and_module_scopes(self):
        code = """import pathlib
Paths = pathlib
ok = Paths.Path()
class Holder:
    Local = pathlib
    ok = Local.Path()
    def method(self):
        return Paths.Path(), Local.Path()
def unrelated():
    return Local.Path()
Local.Path()"""
        findings, _ = self.scan_targets("python", "source", (), (code,), "")
        self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                         [("K1", "Local", line) for line in (9, 11, 12)])

    def test_python_quoted_types_resolve_in_completed_scopes(self):
        for statement in (
            'Record: t.TypeAlias = "MissingBase"',
            'Record: t.TypeAlias = list["MissingBase"]',
            'Record = t.NewType("Record", list["MissingBase"])',
            'Record = t.NewType("Record", tp="MissingBase")',
            'field: "MissingBase"',
            'field: t.Annotated["MissingBase", "Metadata"]',
            'def read(value: "list[MissingBase]"): pass',
        ):
            for declaration in ("", "class MissingBase: pass", "import example as MissingBase"):
                with self.subTest(statement=statement, declaration=declaration):
                    code = f"import typing as t\n{statement}\n{declaration}"
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["line"], f["context"]) for f in findings],
                                     [] if declaration else [("K1", "MissingBase", 3, "type")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires type statement syntax")
    def test_python_quoted_type_statement_arguments(self):
        code = 'type Record = list["MissingBase"]\ntype Valid = list["DeclaredLater"]\nclass DeclaredLater: pass'
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("MissingBase", 0, "type")])

    def test_python_quoted_types_exclude_values_and_preserve_positions(self):
        code = """import typing as t
from typing import Literal as choice, Annotated as tagged
field: t.Literal["MissingValue"]
record: tagged[choice["OtherValue"], "Metadata", list["MoreMetadata"]]
alias: t.TypeAlias = "t.Annotated[int, 'Metadata']"
invalid: "not a type"
def read() -> "tuple[MissingLeft, MissingRight]": pass
Implicit = list["Value"]
import settings
print(settings.Config["Value"])"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Annotated", 1, "import"),
                          ("MissingLeft", 6, "return"), ("MissingRight", 6, "return")])

    def test_python_escaped_newlines_keep_quoted_types_on_the_source_line(self):
        statements = [r'field: "list[\nMissingBase]"', r'Record: t.TypeAlias = "list[\nMissingBase]"',
                      r'Record = t.NewType("Record", "list[\nMissingBase]")']
        if sys.version_info >= (3, 12):
            statements.append(r'type Record = "list[\nMissingBase]"')
        for statement in statements:
            with self.subTest(statement=statement):
                code = f"import typing as t\n{statement}\nValueError()"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("MissingBase", 1, "type"), ("ValueError", 2, "ctor")])

    def test_python_single_line_toml_keeps_all_quoted_type_names(self):
        content = r'code = "field: \"tuple[\\nMissingLeft, MissingRight, int]\""'
        findings, stats = self.scan_targets("python", "source", (), (content,), "", key=None)
        self.assertEqual(stats["scan_errors"], 0)
        self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                         [("K1", "MissingLeft", 1), ("K1", "MissingRight", 1)])

    def test_python_newtype_exports_and_checks_base_types(self):
        allow = '[language.python.stdlib]\nreason = "Typing factory"\nnames = ["NewType"]'
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for module in ("typing", "typing_extensions"):
            for setup, factory in (
                (f"from {module} import NewType", "NewType"),
                (f"from {module} import NewType as make", "make"),
                (f"import {module}", f"{module}.NewType"),
                (f"import {module} as t", "t.NewType"),
            ):
                for base in ("int", "Code", "list[Code]", "tp=Code", "MissingBase", "tp=MissingBase",
                             "list[MissingBase]"):
                    with self.subTest(setup=setup, base=base):
                        provider = f'{setup}\nclass Code: pass\nRecord = {factory}("Record", {base})'
                        findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "", allow)
                        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                         [("K1", "MissingBase", "type")] if "MissingBase" in base else [])

    def test_python_unrelated_newtype_calls_are_values(self):
        for setup, factory in (("import other", "other.NewType"),
                               ("def NewType(name, value): pass", "NewType"),
                               ("import typing as t\nt.NewType = factory", "t.NewType")):
            with self.subTest(setup=setup):
                provider = f'{setup}\nRecord = {factory}("Record", Key)'
                findings, _ = self.scan_targets("python", "source", (), (provider, "Record()"), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "Record", "ctor")])

    def test_python_type_parameter_factories_export_template_declarations(self):
        allow = '[language.python.stdlib]\nreason = "Typing module"\nnames = ["typing_extensions"]'
        consumer = "from schema import WidgetItem\ndef identity(value: WidgetItem) -> WidgetItem: return value"
        for module in ("typing", "typing_extensions"):
            for member in ("TypeVar", "ParamSpec", "TypeVarTuple"):
                for setup, factory in (
                    (f"from {module} import {member}", member),
                    (f"from {module} import {member} as make", "make"),
                    (f"import {module}", f"{module}.{member}"),
                    (f"import {module} as t", f"t.{member}"),
                ):
                    with self.subTest(setup=setup, factory=factory):
                        provider = f'{setup}\nWidgetItem = {factory}("WidgetItem")'
                        findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "", allow)
                        self.assertEqual(findings, [])

    def test_unpacked_python_type_parameters_export_only_paired_factories(self):
        consumer = "from schema import WidgetItem, OtherItem"
        for shape in ("WidgetItem, OtherItem", "[WidgetItem, OtherItem]"):
            with self.subTest(shape=shape):
                provider = f'from typing import TypeVar\n{shape} = TypeVar("WidgetItem"), TypeVar("OtherItem")'
                findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                self.assertEqual(findings, [])
                mixed = provider.replace('TypeVar("OtherItem")', 'dict()')
                findings, _ = self.scan_targets("python", "source", (), (mixed, consumer), "")
                self.assertEqual([(f["name"], f["context"]) for f in findings], [("OtherItem", "import")])

    def test_python_type_parameters_export_from_module_suites_only(self):
        consumer = "from schema import WidgetItem\ndef identity(value: WidgetItem) -> WidgetItem: return value"
        for member in ("TypeVar", "ParamSpec", "TypeVarTuple"):
            for suite in ("with warnings.catch_warnings():", "if enabled:", "try:", "for item in items:",
                          "class Holder:", "def local():"):
                with self.subTest(member=member, suite=suite):
                    provider = (f"import warnings\nfrom typing import {member}\n{suite}\n"
                                f'    WidgetItem = {member}("WidgetItem")')
                    if suite == "try:":
                        provider += "\nfinally: pass"
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                    expected = [("WidgetItem", "import")] if suite.startswith(("class", "def")) else []
                    self.assertEqual([(f["name"], f["context"]) for f in findings], expected)

    def test_python_unpacked_typing_replacements_follow_the_active_suite(self):
        for module in ("typing", "typing_extensions"):
            for member in ("TypeVar", "ParamSpec", "TypeVarTuple"):
                for suite in ("", "class Holder:", "def replace():"):
                    for assignment in ("t.{0}, other = dict, dict", "[other, t.{0}] = [dict, dict]",
                                       "other, [t.{0}] = dict, [dict]"):
                        with self.subTest(module=module, member=member, suite=suite, assignment=assignment):
                            prefix = f"{suite}\n    " if suite else ""
                            indent = "    " if suite else ""
                            code = (f"import {module} as t\n{prefix}{assignment.format(member)}\n"
                                    f'{indent}Item = t.{member}(name="Item", default="NotAType")')
                            uses = check_config._decl_type_uses(code, "python", allowed={"typing_extensions"})
                            self.assertEqual(uses, [])

    def test_python_unpacked_typing_factory_is_captured_before_rebinding(self):
        code = '''import typing as t
from typing import TypeVar as restore
t.TypeVar = dict
restore, [t.TypeVar] = dict, [restore]
Item = t.TypeVar("Item", default="MissingType")'''
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("MissingType", 4, "type")])

    def test_python_nested_typing_replacements_follow_the_active_suite(self):
        for module in ("typing", "typing_extensions"):
            for member in ("TypeVar", "ParamSpec", "TypeVarTuple"):
                for suite in ("class Holder:", "def replace():"):
                    with self.subTest(module=module, member=member, suite=suite):
                        code = f'''import {module} as t
import {module} as other
{suite}
    Before = t.{member}("Before", default="MissingBefore")
    t.{member} = dict
    Item = other.{member}(name="Item", default="NotAType")
    from {module} import {member} as make
    More = make(name="More", default="NotAType")
After = t.{member}("After", default="MissingAfter")'''
                        expected = [("MissingBefore", 3, "type")]
                        if suite == "def replace():":
                            expected.append(("MissingAfter", 8, "type"))
                            code += f'\nreplace()\nLater = t.{member}(name="Later", default="NotAType")'
                        self.assertEqual(check_config._decl_type_uses(code, "python", allowed={"typing_extensions"}),
                                         expected)

    def test_python_uncalled_factory_replacement_stays_private(self):
        code = '''import typing as t
def use():
    Item = t.TypeVar("Item", default="MissingType")
def unused():
    t.TypeVar = dict
    Other = t.TypeVar(name="Other", default="NotAType")'''
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("MissingType", 2, "type")])

    def test_python_calls_observe_restored_typing_factory(self):
        code = '''import typing as t
from typing import TypeVar
t.TypeVar = dict
def use():
    Item = t.TypeVar(name="Item", default="MissingType")
def restore():
    t.TypeVar = TypeVar
use()
restore()
use()'''
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("MissingType", 4, "type")])

    def test_python_typevar_checks_constraints_bounds_and_defaults(self):
        for module in ("typing", "typing_extensions"):
            for setup, factory in (
                (f"from {module} import TypeVar", "TypeVar"),
                (f"from {module} import TypeVar as make", "make"),
                (f"import {module}", f"{module}.TypeVar"),
                (f"import {module} as t", "t.TypeVar"),
            ):
                with self.subTest(setup=setup):
                    code = f'''{setup}
class Known: pass
Item = {factory}("ItemName", bound=MissingBound, covariant=Flag)
Choice = {factory}("ChoiceName", MissingFirst, "MissingSecond")
Fallback = {factory}("FallbackName", default=MissingDefault)
Valid = {factory}("ValidName", Known, "Later", default=Known)
Forward = {factory}("ForwardName", bound="Known", default="MissingForward")
class Later: pass
def read(v: Item, x: Choice, y: Fallback) -> Valid: pass'''
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["line"], f["context"]) for f in findings],
                                     [("K1", "MissingBound", 4, "type"), ("K1", "MissingFirst", 5, "type"),
                                      ("K1", "MissingSecond", 5, "type"), ("K1", "MissingDefault", 6, "type"),
                                      ("K1", "MissingForward", 8, "type")])

    def test_python_paramspec_and_typevartuple_check_type_arguments(self):
        allow = '[language.python.stdlib]\nreason = "Typing module"\nnames = ["typing_extensions"]'
        for module in ("typing", "typing_extensions"):
            with self.subTest(module=module):
                code = f'''import {module} as t
from {module} import ParamSpec as params, TypeVarTuple as items
class Known: pass
Args = params("ArgsName", bound="MissingBound", default=[Known, "MissingParam"])
Types = items("TypesName", default=t.Unpack[tuple[MissingItem, ...]])
Valid = t.ParamSpec("ValidName", default=[Known, "Known"])
More = t.TypeVarTuple("MoreName", default="tuple[Known, ...]")'''
                findings, _ = self.scan_targets("python", "source", (), (code,), "", allow)
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", name, "type") for name in ("MissingBound", "MissingParam", "MissingItem")])

    def test_python_type_parameter_factories_require_a_typing_binding(self):
        for setup, factory in (
            ("", "TypeVar"),
            ("import other", "other.TypeVar"),
            ("from other import TypeVar", "TypeVar"),
            ("from .typing import TypeVar", "TypeVar"),
            ("from typing import TypeVar as make\nmake = factory", "make"),
            ("def TypeVar(*args, **kwargs): pass", "TypeVar"),
            ("import typing as t\nt.TypeVar = factory", "t.TypeVar"),
            ("import typing as t\nt = other", "t.ParamSpec"),
            ("import typing_extensions as t\nt.TypeVarTuple = factory", "t.TypeVarTuple"),
        ):
            with self.subTest(setup=setup):
                code = f'{setup}\nItem = {factory}("ItemName", Key, "Choice", bound=Limit, default="Value")'
                self.assertEqual(check_config._decl_type_uses(code, "python"), [])
                self.assertNotIn("Item", [decl.name for decl in check_config._decl_parse(code, "python")])

    def test_python_type_alias_marker_follows_typing_imports(self):
        allow = '[target.source.stdlib]\nreason = "Typing marker"\nnames = ["TypeAlias"]'
        for statement, marker in (("import typing", "typing.TypeAlias"),
                                  ("import typing as t", "t.TypeAlias"),
                                  ("from typing import TypeAlias", "TypeAlias"),
                                  ("from typing import TypeAlias as Marker", "Marker")):
            with self.subTest(marker=marker):
                code = f"""{statement}
class Known: pass
Alias: {marker} = MissingType
Good: {marker} = Known
Other: unrelated.TypeAlias = Value"""
                findings, _ = self.scan_targets("python", "source", (), (code,), "", allow)
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType")])

    def test_python_quoted_type_alias_markers_check_and_export_aliases(self):
        allow = '[target.source.stdlib]\nreason = "Typing marker"\nnames = ["TypeAlias"]'
        consumer = "from schema import Record, Valid, Other"
        for module in ("typing", "typing_extensions"):
            for setup, marker in ((f"import {module}", f"{module}.TypeAlias"),
                                  (f"import {module} as t", "t.TypeAlias"),
                                  (f"from {module} import TypeAlias", "TypeAlias"),
                                  (f"from {module} import TypeAlias as Marker", "Marker")):
                with self.subTest(setup=setup):
                    provider = (f'{setup}\nRecord: "{marker}" = "MissingBase"\n'
                                f'Valid: "{marker}" = int\nOther: "unrelated.TypeAlias" = "Ignored"')
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "", allow)
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", "MissingBase", "type"), ("K1", "Other", "import")])

    def test_python_type_alias_exports_share_marker_resolution(self):
        allow = '[target.source.stdlib]\nreason = "Typing marker"\nnames = ["TypeAlias"]'
        for statement, marker in (("import typing", "typing.TypeAlias"),
                                  ("import typing as t", "t.TypeAlias"),
                                  ("from typing import TypeAlias", "TypeAlias"),
                                  ("from typing_extensions import TypeAlias as Marker", "Marker")):
            with self.subTest(marker=marker):
                provider = f"""{statement}
Row: {marker} = int
Invalid: {marker} = MissingType
Other: unrelated.TypeAlias = int
def build():
    Local: {marker} = int"""
                consumer = """from schema import Row, Other, Local
def apply(value: Row):
    pass"""
                findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "", allow)
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K1", "MissingType", "type"), ("K1", "Other", "import"),
                                       ("K1", "Local", "import")])

    def test_python_nested_definitions_bind_only_in_the_owning_suite(self):
        code = """def outer():
    class Local: pass
    def Factory():
        return Local()
    return Factory()
class Container:
    class Nested: pass
    item = Nested()
    def method(self):
        return Nested()
Local.make()
Nested.make()
Factory()
Container()"""
        consumer = "from schema import Local, Nested, Container"
        findings, _ = self.scan_targets("python", "source", (), (code, consumer), "")
        self.assertCountEqual([(f["name"], f["context"]) for f in findings],
                              [("Nested", "ctor"), ("Local", "receiver"), ("Nested", "receiver"),
                               ("Factory", "ctor"), ("Local", "import"), ("Nested", "import")])

    def test_python_handler_ownership_and_deletion_precede_outer_names(self):
        for outer in ("import pathlib as Fault", "class Fault: pass"):
            for directive in ("global Fault", "pass"):
                with self.subTest(outer=outer, directive=directive):
                    code = f"""{outer}
def run():
    {directive}
    try:
        1 / 0
    except Exception as Fault:
        Fault.add_note("details")
    Fault.Path()
    import pathlib as Fault
    Fault.Path()"""
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings], [("K1", "Fault", 9)])
        code = """def run():
    global Fault
    try: pass
    except Exception as Fault:
        Fault.add_note("details")
    Fault.make()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Fault", 5, "receiver")])

    def test_python_uncalled_functions_do_not_modify_enclosing_bindings(self):
        code = """import pathlib as Fault
def unused():
    global Fault, Factory
    try: pass
    except Exception as Fault:
        Fault.add_note("details")
    Fault.Path()
    def Factory(): pass
    Factory()
Fault.Path()
Factory()
def outer():
    import pathlib as Local
    def nested():
        nonlocal Local
        try: pass
        except Exception as Local:
            Local.add_note("details")
        Local.Path()
    Local.Path()"""
        findings, _ = self.scan_targets("python", "source", (), (code,), "")
        self.assertEqual([(f["name"], f["line"]) for f in findings],
                         [("Fault", 8), ("Factory", 12), ("Local", 20)])
        code = """def install():
    global Factory
    def Factory(): pass
Factory()
install()
Factory()
def delayed():
    global Later
    import pathlib as Later
    yield Later.Path()
delayed()
Later.Path()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Factory", 3, "ctor"), ("Later", 11, "receiver")])

    def test_python_nested_globals_take_effect_at_the_call_or_class_suite(self):
        for suite, call in (("def change():", "change()"), ("class Change:", "pass")):
            with self.subTest(suite=suite):
                code = f"""import pathlib as Fault
def outer():
    {suite}
        global Factory, Fault
        def Factory(): pass
        try: 1 / 0
        except Exception as Fault: pass
    {call}
    Factory()
    Fault.Path()
Factory()
Fault.Path()
outer()
Factory()
Fault.Path()"""
                findings, _ = self.scan_targets("python", "source", (), (code,), "")
                self.assertEqual([(f["name"], f["line"]) for f in findings],
                                 [("Fault", 11), ("Factory", 12), ("Fault", 16)])
        code = """import pathlib as Paths
def outer(Paths):
    def wipe():
        global Paths
        del Paths
    wipe()
    Paths.Path()
Paths.Path()
outer(Paths)
Paths.Path()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Paths", 9, "receiver")])

    def test_python_module_deletion_restores_builtin_exception_lookup(self):
        for deletion in ("del Exception", "def wipe():\n    global Exception\n    del Exception\nwipe()"):
            with self.subTest(deletion=deletion):
                code = f"""Exception = ValueError
{deletion}
try: 1 / 0
except Exception: pass
class Problem(Exception): pass
def local():
    Exception = ValueError
    del Exception
    try: 1 / 0
    except Exception: pass"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Exception", code.count("\n"), "type")])

    def test_python_direct_calls_find_enclosing_function_effects(self):
        for suite, call in (("def outer():", "outer()"), ("class Outer:", "pass")):
            with self.subTest(suite=suite):
                code = f"""import pathlib as Fault
def wipe():
    global Fault
    del Fault
def install():
    global Factory
    def Factory(): pass
{suite}
    Fault.Path()
    wipe()
    Fault.Path()
    install()
    Factory()
{call}
Fault.Path()
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 10, "receiver"), ("Fault", 14, "receiver")])
        code = """def outer():
    def install():
        global Factory
        def Factory(): pass
    def shadow(install):
        install()
        Factory()
    def inner():
        install()
        Factory()
    inner()
    Factory()
Factory()
outer()
Factory()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Factory", 6, "ctor"), ("Factory", 12, "ctor")])

    def test_python_direct_calls_resolve_later_enclosing_declarations(self):
        code = """def install():
    global Factory
    def Factory(): pass
def outer():
    def inner():
        install()
        Factory()
    def install(): pass
    inner()
outer()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Factory", 6, "ctor")])
        code = """def outer():
    def inner():
        install()
        Factory()
    def install():
        global Factory
        def Factory(): pass
    inner()
outer()
Factory()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    def test_python_closure_reads_follow_calls(self):
        for calls, expected in (("install(); use()", []), ("use(); install()", [("Factory", 1, "ctor")])):
            with self.subTest(calls=calls):
                code = f"""def outer():
    def use(): Factory()
    def install():
        nonlocal Factory
        def Factory(): pass
    {calls}
    Factory = None
outer()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"), expected)
        for calls in ("use(); del Fault", "del Fault; use()", "use(); del Fault; use()"):
            with self.subTest(calls=calls):
                code = f"""import pathlib as Fault
def use(): Fault.Path()
{calls}"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 1, "receiver")] if calls.endswith("use()") else [])
        code = """def use(value): Factory()
def install():
    global Factory
    def Factory(): pass
use(install())"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    def test_python_repeated_calls_resolve_current_bindings(self):
        install = "def install():\n    global Factory\n    def Factory(): pass"
        noop = "def install(): pass"
        for first, second in ((install, noop), (noop, install)):
            with self.subTest(first=first):
                code = f"""def run(): install()
{first}
run()
{"del Factory" if first == install else "pass"}
{second}
run()
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Factory", 8, "ctor")] if second == noop else [])

    def test_python_repeated_call_graph_reuses_only_unchanged_bindings(self):
        depth = 12
        definitions = ["def leaf(): Fault.Path()"]
        name = "leaf"
        for i in range(depth):
            definitions.append(f"def step{i}(): {name}(); {name}()")
            name = f"step{i}"
        visitor = check_config._DeclPythonUses
        for change in ("pass", "del Fault"):
            with self.subTest(change=change):
                code = "\n".join([*definitions, "import pathlib as Fault", f"{name}()", change, f"{name}()"])
                with mock.patch.object(visitor, "visit_body", autospec=True, side_effect=visitor.visit_body) as visits:
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [] if change == "pass" else [("Fault", 0, "receiver")])
                    self.assertLessEqual(visits.call_count, 1 + (depth + 1) * (1 if change == "pass" else 2))

    def test_python_repeated_calls_reuse_private_and_idempotent_effects(self):
        visitor = check_config._DeclPythonUses
        for setup, body in (("", "items = [1]; items.clear()"),
                            ("", "global Factory; Factory = int"),
                            ("Factory = int", "global Factory; Factory = int")):
            with self.subTest(setup=setup, body=body):
                lines = [setup, f"def leaf(): {body}"]
                name = "leaf"
                for i in range(12):
                    lines.append(f"def step{i}(): {name}(); {name}()")
                    name = f"step{i}"
                lines.append(f"{name}()")
                if "global" in body:
                    lines.append("Factory()")
                with mock.patch.object(visitor, "visit_body", autospec=True,
                                       side_effect=visitor.visit_body) as visits:
                    self.assertEqual(check_config._decl_type_uses("\n".join(lines), "python"), [])
                    self.assertEqual(visits.call_count, 14)

    def test_python_repeated_calls_reuse_identical_iterable_bindings(self):
        visitor = check_config._DeclPythonUses
        for source in ("shared", "items"):
            with self.subTest(source=source):
                lines = ["items = shared = [1]", f"def leaf(): global items; items = {source}"]
                name = "leaf"
                for i in range(12):
                    lines.append(f"def step{i}(): {name}(); {name}()")
                    name = f"step{i}"
                lines.append(f"{name}()")
                with mock.patch.object(visitor, "visit_body", autospec=True,
                                       side_effect=visitor.visit_body) as visits:
                    self.assertEqual(check_config._decl_type_uses("\n".join(lines), "python"), [])
                    self.assertEqual(visits.call_count, 14)
        # Equal lengths do not imply that a rebinding preserves the old alias.
        code = """items = [1]
shared = [2]
def change(): global items; items = shared
change()
shared.clear()
[(Factory := int) for _ in items]
Factory()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Factory", 6, "ctor")])

    def test_python_repeated_calls_observe_shared_mutations_and_rebinding(self):
        for setup, body in (("items = [1, 2]", "items.pop()"),
                            ("items = [1, 2]", "alias = items; alias.pop()"),
                            ("items = [1]", "global items; items = None")):
            with self.subTest(body=body):
                code = f"""{setup}
def change(): {body}
change()
change()
[(Factory := int) for _ in items]
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"), [("Factory", 5, "ctor")])
        code = """import pathlib as Fault
def use(): Fault.Path()
def change():
    global Fault
    use()
    del Fault
use()
change()
change()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Fault", 1, "receiver")])
        code = """def install():
    global Factory
    Factory = int
install()
del Factory
install()
Factory()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires type statement syntax")
    def test_python_type_alias_value_uses_completed_scope(self):
        for binding in ("", "from pathlib import Path as FilePath"):
            with self.subTest(binding=binding):
                code = f"type Record = FilePath\n{binding}\nx = Record.__value__"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Path", 1, "import")] if binding else [("FilePath", 0, "type")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires type statement syntax")
    def test_python_explicit_type_alias_reads_use_first_access(self):
        for access in ("Record.__value__", "Record.__value__()"):
            for before, after in (("", "from pathlib import Path as FilePath"),
                                  ("from pathlib import Path as FilePath", "del FilePath")):
                with self.subTest(access=access, before=before):
                    code = f"{before}\ntype Record = FilePath\nx = {access}\n{after}\ny = {access}"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("Path", 0, "import")] if before else
                                     [("FilePath", 1, "type"), ("Path", 3, "import")])

    def test_python_module_class_cannot_supply_its_own_binding(self):
        for prior in ("", "Factory = int"):
            with self.subTest(prior=prior):
                code = f"{prior}\nclass Factory:\n    instance = Factory()\nFactory()"
                findings, _ = self.scan_targets("python", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [] if prior else [("K1", "Factory", "ctor")])

    def test_python_class_name_binds_after_its_suite(self):
        for prior in ("", "Factory = int"):
            with self.subTest(prior=prior):
                code = f"""def make():
    {prior}
    class Factory:
        instance = Factory()
    Factory()
make()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if prior else [("Factory", 3, "ctor")])

    def test_python_deferred_annotations_use_completed_scopes(self):
        for signature, context in (("(p: FilePath)", "type"), ("() -> FilePath", "return")):
            for nested in (False, True):
                for defined in (False, True):
                    with self.subTest(signature=signature, nested=nested, defined=defined):
                        lines = ["from __future__ import annotations"]
                        if nested:
                            lines.append("def outer():")
                        indent = "    " if nested else ""
                        lines.append(f"{indent}def use{signature}: pass")
                        if defined:
                            lines.append(indent + ("class FilePath: pass" if nested else
                                                   "from pathlib import Path as FilePath"))
                        if nested:
                            lines.append("outer()")
                        expected = [] if defined else [("FilePath", 1 + nested, context)]
                        if defined and not nested:
                            expected.append(("Path", 2, "import"))
                        self.assertEqual(check_config._decl_type_uses("\n".join(lines), "python"), expected)

    def test_python_generator_reads_at_consumption(self):
        for consume in ("next(g)", "list(g)"):
            for before, after in (("", "import pathlib as Fault"), ("import pathlib as Fault", "del Fault")):
                with self.subTest(consume=consume, before=before):
                    code = f"{before}\ng = (Fault.Path() for _ in [1])\n{after}\n{consume}"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("Fault", 1, "receiver")] if before else [])
        code = """g = (Fault.Path() for _ in Source.items())
import pathlib as Source, pathlib as Fault
next(g)"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Source", 0, "receiver")])
        for values in ("values", "[1, 2]"):
            code = f"g = (Fault.Path() for _ in {values})\nnext(g)\nimport pathlib as Fault"
            self.assertEqual(check_config._decl_type_uses(code, "python"), [("Fault", 0, "receiver")])
        code = """import pathlib as Fault
g = (Fault.Path() for _ in [1, 2])
next(g)
del Fault
next(g)"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Fault", 1, "receiver")])

    def test_python_loops_and_builtin_consumers_read_generators_immediately(self):
        for consume in ("for x in g: pass", "sum(g)", "list(g)", "tuple(g)", "set(g)", "any(g)", "all(g)"):
            for before, after in (("", "import pathlib as Fault"), ("import pathlib as Fault", "del Fault")):
                with self.subTest(consume=consume, before=before):
                    code = f"{before}\ng = (Fault.Path() for _ in [1])\n{consume}\n{after}"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [] if before else [("Fault", 1, "receiver")])
        code = """def sum(values): pass
g = (Fault.Path() for _ in [1])
sum(g)
import pathlib as Fault"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_extend_distinguishes_user_instances_from_lists(self):
        for setup, receiver, consumes in (
            ("sink = Sink[int]()", "sink", False),
            ("class Registry: sink = Sink()", "Registry.sink", False),
            ("class Registry: sink = Sink[int]()", "Registry.sink", False),
            ("class Registry[T]: sink = Sink()", "Registry[int].sink", False),
            ("class Registry[T]: sink = []", "Registry[int].sink", True),
            ("sink = list[int]()", "sink", True),
            ("class Registry: sink = []", "Registry.sink", True),
        ):
            with self.subTest(setup=setup):
                code = f"""class Sink[T]:
    def extend(self, values): pass
{setup}
g = ((Factory := int) for _ in [1])
{receiver}.extend(g)
Factory()"""
                findings, _ = self.scan_targets("python", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [] if consumes else [("K1", "Factory", "ctor")])

    def test_python_generator_local_assignment_expressions(self):
        for consume in ("", "next(g)"):
            for binding in ("(Factory := int)", "False and (Factory := int)"):
                with self.subTest(consume=consume, binding=binding):
                    code = f"def defer():\n    {binding}\n    yield Factory()\ng = defer()\n{consume}"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("Factory", 2, "ctor")] if binding.startswith("False") else [])

    def test_python_generator_function_reads_at_consumption(self):
        for consume in ("next(g)", "list(g)", "for x in g: pass"):
            for before, after in (("", "import pathlib as Fault"), ("import pathlib as Fault", "del Fault")):
                with self.subTest(consume=consume, before=before):
                    code = f"{before}\ndef defer():\n    yield Fault.Path()\ng = defer()\n{after}\n{consume}"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("Fault", 2, "receiver")] if before else [])
        for consume in ("", "next(g)"):
            with self.subTest(consume=consume):
                code = f"""def defer():
    global Factory
    (Factory := int)
    yield Factory()
g = defer()
{consume}
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if consume else [("Factory", 6, "ctor")])

    def test_python_qualified_builtin_consumers_run_generators_immediately(self):
        for setup, consume in (
            ("import builtins", "builtins.list(defer())"),
            ("import builtins", "builtins.list[int](defer())"),
            ("import builtins as b", "b.sorted(defer())"),
            ("import builtins", "builtins.list().extend(defer())"),
            ("", "list.extend([], defer())"),
            ("import builtins", "builtins.list.extend([], defer())"),
            ("", "list[int].extend([], defer())"),
            ("from builtins import list as collect", "collect.extend([], defer())"),
        ):
            for before, after in (("", "import pathlib as Fault"), ("import pathlib as Fault", "del Fault")):
                with self.subTest(consume=consume, before=before):
                    code = f"""{setup}
{before}
def defer():
    global Factory
    Factory = int
    yield Fault.Path()
{consume}
Factory()
{after}"""
                    findings, _ = self.scan_targets("python", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if before else [("K1", "Fault", "receiver")])
        for setup in ("import other as b", "import builtins as b\nb = other"):
            with self.subTest(setup=setup):
                code = f"{setup}\ndef defer(): yield Fault.Path()\nb.list(defer())\nimport pathlib as Fault"
                self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    def test_python_dictionary_constructor_comprehension_effects(self):
        for source, nonempty in (("dict(k=1)", True), ('dict({"k": 1})', True),
                                 ('dict([("k", 1)])', True), ("dict()", False),
                                 ("dict({})", False), ("dict(**unknown)", False)):
            with self.subTest(source=source):
                bind = f"[(Factory := int) for _ in {source}]\nFactory()"
                wipe = ("import pathlib as Fault\ndef wipe(): global Fault; del Fault\n"
                        f"[wipe() for _ in {source}]\nFault.Path()")
                self.assertEqual(check_config._decl_type_uses(bind, "python"),
                                 [] if nonempty else [("Factory", 1, "ctor")])
                self.assertEqual(check_config._decl_type_uses(wipe, "python"),
                                 [("Fault", 3, "receiver")] if nonempty else [])

    def test_python_eager_builtin_generator_reads_respect_shadowing(self):
        for name in ("sorted", "min", "max", "frozenset", "dict", "bytes", "bytearray"):
            for before, after, missing in (("", "import pathlib as Fault", True),
                                           ("import pathlib as Fault", "del Fault", False),
                                           (f"def {name}(values): pass", "import pathlib as Fault", False)):
                with self.subTest(name=name, before=before):
                    code = f"{before}\ng = (Fault.Path() for _ in [1])\n{name}(g)\n{after}"
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [("Fault", 1, "receiver")] if missing else [])

    def test_python_generator_construction_preserves_enclosing_iterables(self):
        for statement in ("yield", "return"):
            for setup, action, use, binds in (
                ("items = [1 for _ in [1]]", "items.clear()",
                 "[(Factory := int) for _ in items]", statement == "yield"),
                ("g = ((Factory := int) for _ in [1])", "next(g)", "pass", statement == "return"),
            ):
                with self.subTest(statement=statement, action=action):
                    code = f"""{setup}
def defer():
    {action}
    {statement} 0
result = defer()
{use}
Factory()"""
                    self.assertEqual(check_config._decl_type_uses(code, "python"),
                                     [] if binds else [("Factory", 6, "ctor")])

    def test_python_dictionary_entries_run_in_pairs(self):
        for entries in ("1: wipe(), Fault.Path(): 0", "Fault.Path(): 0, 1: wipe()"):
            with self.subTest(entries=entries):
                code = f"""import pathlib as Fault
def wipe():
    global Fault
    del Fault
d = {{{entries}}}"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 4, "receiver")] if entries.startswith("1") else [])

    def test_python_constant_conditions_control_effects(self):
        for expression, runs in (
            ("not False and change()", True), ("not True and change()", False),
            ("[1] and change()", True), ("[] and change()", False),
            ("[] or change()", True), ("(1,) or change()", False),
            ("(True and True) and change()", True), ("(False or False) and change()", False),
            ("change() if not False else 0", True), ("change() if not {} else 0", True),
            ("change() if not {1} else 0", False), ("[*values] and change()", False),
        ):
            with self.subTest(expression=expression):
                code = f"""import pathlib as Fault
def change():
    global Fault, Factory
    del Fault
    def Factory(): pass
[{expression} for _ in [1]]
Fault.Path()
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 6, "receiver")] if runs else [("Factory", 7, "ctor")])

    def test_python_collection_mutation_invalidates_iteration_evidence(self):
        for method in ("items.clear()", "items.pop()", "items.remove(1)", "alias.clear()", "items.count(1)"):
            with self.subTest(method=method):
                code = f"""def install():
    global Factory
    def Factory(): pass
items = [1 for x in [1]]
alias = items
{method}
[install() for _ in items]
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if method == "items.count(1)" else [("Factory", 7, "ctor")])

    def test_python_slice_writes_invalidate_shared_iteration_counts(self):
        for action, runs in (("del items[:]", False), ("alias[:] = []", False),
                             ("copy = items[:]", True), ("alias[0] = 2", True)):
            with self.subTest(action=action):
                code = f"items = [1]\nalias = items\n{action}\n[(Factory := int) for _ in items]\nFactory()"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if runs else [("Factory", 4, "ctor")])

    def test_python_subscript_mutations_update_shared_iteration_counts(self):
        for values, action, runs in (("[1]", "items[:] = [2]", True),
                                     ("[]", "alias[:] = [2]", True),
                                     ("[1, 2]", "alias[:] = [2]; items.pop()", False),
                                     ("[1, 2]", "del items[:1]", True),
                                     ("[1]", "del alias[:1]", False),
                                     ("[1, 2]", "del alias[0]", True),
                                     ("[1]", "del items[0]", False),
                                     ("[1, 2]", "items[::2] = [3]; items.pop()", True)):
            with self.subTest(values=values, action=action):
                code = f"items = alias = {values}\n{action}\n[(Factory := int) for _ in items]\nFactory()"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if runs else [("Factory", 3, "ctor")])

    def test_python_single_removals_preserve_remaining_iterations(self):
        for method, one, two in (("remove(1)", "[1]", "[1, 2]"), ("popitem()", "{1: 0}", "{1: 0, 2: 0}")):
            for values in (one, two):
                for receiver in ("items", "alias"):
                    with self.subTest(method=method, values=values, receiver=receiver):
                        code = (f"items = alias = {values}\n{receiver}.{method}\n"
                                "[(Factory := int) for _ in items]\nFactory()")
                        self.assertEqual(check_config._decl_type_uses(code, "python"),
                                         [] if values == two else [("Factory", 3, "ctor")])

    def test_python_pop_removes_one_guaranteed_iteration(self):
        for values, pops, runs in (("[1]", 1, False), ("[1, 2]", 1, True), ("[1, 2]", 2, False)):
            with self.subTest(values=values, pops=pops):
                code = f"""items = [x for x in {values}]
alias = items
{"; ".join(["alias.pop()"] * pops)}
[(Factory := int) for _ in items]
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if runs else [("Factory", 4, "ctor")])

    def test_python_comprehension_rechecks_the_iterated_collection_before_replay(self):
        for action, repeats in (("items.clear()", False), ("alias.clear()", False),
                                ("items.pop()", False), ("other.clear()", True)):
            with self.subTest(action=action):
                code = f"""import pathlib as Fault
def wipe():
    global Fault
    del Fault
items = alias = [1, 2]
other = [1]
[(Fault.Path(), {action}, wipe()) for _ in items]"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 6, "receiver")] if repeats else [])

    def test_python_signed_range_iterations(self):
        for args, runs in (("1, 0, -1", True), ("-1, 0", True), ("-1, -2", False),
                           ("0, 1, -1", False), ("0, 1, 0", False), ("+1", True)):
            with self.subTest(args=args):
                code = f"[(Factory := int) for _ in range({args})]\nFactory()"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if runs else [("Factory", 1, "ctor")])

    def test_python_comprehension_calls_and_walrus_share_write_order(self):
        for actions in ("wipe(), (Fault := int)", "(Fault := int), wipe()"):
            with self.subTest(actions=actions):
                code = f"""import pathlib as Fault
def wipe():
    global Fault
    del Fault
[({actions}) for _ in range(1)]
Fault()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if actions.startswith("wipe") else [("Fault", 5, "ctor")])

    def test_python_unreachable_calls_do_not_install_bindings(self):
        for statements, runs in (
            ("if False: install()", False), ("if True: install()", True),
            ("if True: pass\nelse: install()", False), ("if False: pass\nelse: install()", True),
            ("def run(): return; install()\nrun()", False), ("def run(): install(); return\nrun()", True),
            ("[3 < 2 < install() for _ in [1]]", False), ("[1 < 2 < install() for _ in [1]]", True),
        ):
            with self.subTest(statements=statements):
                code = f"""def install():
    global Factory
    def Factory(): pass
{statements}
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if runs else [("Factory", code.count("\n"), "ctor")])

    def test_python_comprehension_rechecks_after_first_iteration(self):
        for values, repeats in (("[1]", False), ("[1, 2]", True), ("range(2)", True), ("items", True),
                                ("range(100000000000000000000)", True), ("(1, 2)", True), ("{1, 1}", False)):
            with self.subTest(values=values):
                code = f"""import pathlib as Fault
def wipe():
    global Fault
    del Fault
items = [1, 2]
[(Fault.Path(), wipe()) for _ in {values}]"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 5, "receiver")] if repeats else [])

    def test_python_annotated_assignment_reads_before_binding(self):
        for value in ("Factory()", "int"):
            with self.subTest(value=value):
                code = f"Factory: object = {value}\nFactory()"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if value == "int" else [("Factory", 0, "ctor")])

    def test_python_forward_calls_propagate_effects_through_long_chains(self):
        depth = 300
        calls = [f"def step{i}(): step{i + 1}()" for i in range(depth)]
        code = "\n".join(calls) + f"""
def step{depth}():
    global Factory
    def Factory(): pass
Factory()
step0()
Factory()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Factory", depth + 3, "ctor")])

    def test_python_later_locals_own_nonlocal_writes_and_deletions(self):
        for binding in ("Factory = None", "import pathlib as Factory"):
            with self.subTest(binding=binding):
                code = f"""def outer():
    def install():
        nonlocal Factory
        def Factory(): pass
    install()
    Factory()
    {binding}
outer()
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"), [("Factory", 8, "ctor")])
        code = """import pathlib as Fault
def outer():
    def wipe():
        nonlocal Fault
        import pathlib as Fault
        del Fault
    wipe()
    Fault.Path()
    import pathlib as Fault
    Fault.Path()
outer()
Fault.Path()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Fault", 7, "receiver")])

    def test_python_comprehension_effects_require_guaranteed_iteration(self):
        for expression, eager in (
            ("[change() for _ in (1,)]", True),
            ("{change() for _ in [1]}", True),
            ("{k: change() for k in {1}}", True),
            ("{change(): k for k in {1: 2}}", True),
            ("[change() for _ in 'x']", True),
            ("[change() for i in [1] for j in (2,)]", True),
            ("(change() for _ in (1,))", False),
            ("[change() for _ in []]", False),
            ("[change() for _ in b'']", False),
            ("{change() for _ in values}", False),
            ("[change() for _ in (1,) if flag]", False),
            ("[change() for i in [1] for j in ()]", False),
            ("[change() for i in [*values]]", False),
            ("[change() for k in {**mapping}]", False),
        ):
            with self.subTest(expression=expression):
                code = f"""import pathlib as Fault
def change():
    global Fault, Factory
    del Fault
    def Factory(): pass
{expression}
Fault.Path()
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 6, "receiver")] if eager else [("Factory", 7, "ctor")])

    def test_python_comprehension_expression_effects(self):
        for expression, runs in (
            ("[False and change() for _ in [1]]", False),
            ("[True or change() for _ in [1]]", False),
            ("[True and change() for _ in [1]]", True),
            ("[change() if False else 0 for _ in [1]]", False),
            ("[0 for _ in [1] if change()]", True),
            ("[0 for _ in [1] if False if change()]", False),
            ("[0 for _ in [1] if change() for j in ()]", True),
            ("[change() for _ in [1] if True]", True),
        ):
            with self.subTest(expression=expression):
                code = f"""import pathlib as Fault
def change():
    global Fault, Factory
    del Fault
    def Factory(): pass
{expression}
Fault.Path()
Factory()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", 6, "receiver")] if runs else [("Factory", 7, "ctor")])
        code = """def install():
    global Factory
    def Factory(): pass
    return True
[Factory() for _ in [1] if install()]"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    def test_python_comprehension_walrus_execution(self):
        for expression, binds in (
            ("g = ((Factory := int) for _ in (1,))", False),
            ("[(Factory := int) for _ in ()]", False),
            ("[(Factory := int) for _ in (1,)]", True),
            ("[(Factory := int) for _ in range(0)]", False),
            ("[(Factory := int) for _ in range(1)]", True),
            ("[False and (Factory := int) for _ in [1]]", False),
            ("[(Factory := int) for _ in [1] if False]", False),
            ("[0 for _ in [1] if (Factory := int)]", True),
            ("[[(Factory := int) for _ in [1]] for _ in []]", False),
        ):
            with self.subTest(expression=expression):
                code = f"{expression}\nFactory()"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [] if binds else [("Factory", 1, "ctor")])

    def test_python_transitive_nonlocal_effects_reach_the_binding_owner(self):
        for deletion in ("del Fault", "try: 1 / 0\n            except Exception as Fault: pass"):
            with self.subTest(deletion=deletion):
                code = f"""def outer():
    import pathlib as Fault
    def middle():
        def wipe():
            nonlocal Fault
            {deletion}
        Fault.Path()
        wipe()
        Fault.Path()
    Fault.Path()
    middle()
    Fault.Path()
outer()"""
                last = code.count("\n") - 1
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Fault", last - 3, "receiver"), ("Fault", last, "receiver")])
        code = """def outer():
    def middle():
        def install():
            nonlocal Fault
            import pathlib as Fault
        install()
        Fault.Path()
    Fault = None
    del Fault
    Fault.Path()
    middle()
    Fault.Path()
outer()
Fault.Path()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Fault", 9, "receiver"), ("Fault", 13, "receiver")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_generic_parameters_are_local_to_the_declaration(self):
        for declaration in ("type Row[Value] = list[Value]",
                            "class Container[Value](list[Value]):\n    field: Value\n    def get(self) -> Value: pass",
                            "def identity[Value](value: Value) -> Value:\n    result: Value = value\n    return result"):
            with self.subTest(declaration=declaration):
                code = declaration + "\noutside: Value\nother: MissingType"
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Value", declaration.count("\n") + 1, "type"),
                                  ("MissingType", declaration.count("\n") + 2, "type")])
        code = """class Container[Item]:
    class Local: pass
    def convert[Value](self, data: Local, value: Value) -> Item:
        other: Value
        Local()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"), [("Local", 4, "ctor")])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires generic declaration syntax")
    def test_python_generic_parameter_bounds_and_constraints_check_forward_references(self):
        for declaration in ("type Record[Item: MissingBase] = list[Item]",
                            'class Container[Item: "MissingBase"]: pass',
                            'def read[Item: (MissingBase, "OtherBase")](value: Item) -> Item: pass'):
            with self.subTest(declaration=declaration):
                names = ["MissingBase", "OtherBase"] if "OtherBase" in declaration else ["MissingBase"]
                self.assertEqual(check_config._decl_type_uses(declaration, "python"),
                                 [(name, 0, "type") for name in names])
                code = declaration + "\nclass MissingBase: pass\nclass OtherBase: pass"
                self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    @unittest.skipUnless(sys.version_info >= (3, 13), "requires generic parameter defaults")
    def test_python_generic_parameter_defaults_check_forward_references(self):
        for declaration in ("def read[Item = MissingBase](value: Item) -> Item: pass",
                            'type Record[Item, Value = tuple[Item, "MissingBase"]] = list[Value]',
                            'class Container[**Params = ["MissingBase"]]: pass',
                            "type Record[*Items = *tuple[MissingBase, ...]] = tuple[*Items]"):
            with self.subTest(declaration=declaration):
                self.assertEqual(check_config._decl_type_uses(declaration, "python"),
                                 [("MissingBase", 0, "type")])
                code = declaration + "\nclass MissingBase: pass"
                self.assertEqual(check_config._decl_type_uses(code, "python"), [])

    def test_python_class_patterns_check_the_class_and_bind_captures(self):
        code = """class Known: pass
def build():
    class Local: pass
    match 1:
        case Local(): pass
match 1:
    case Known() as Bound: Bound.run()
    case MissingType() as Found: Found.run()
    case Local(): pass"""
        findings, _ = self.scan_targets("python", "source", (), (code,), "")
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType"), ("K1", "Local")])

    def test_python_exception_types_check_each_tuple_element(self):
        code = """class KnownError(Exception): pass
try: pass
except MissingError: pass
except (KnownError, ValueError, OtherError) as Fault:
    Fault.add_note("details")
except: pass"""
        findings, _ = self.scan_targets("python", "source", (), (code,), "")
        self.assertEqual([(f["kind"], f["name"]) for f in findings],
                         [("K1", "MissingError"), ("K1", "OtherError")])

    def test_python_match_captures_bind_in_the_surrounding_suite(self):
        for pattern, call in (("int() as Found", "Found.bit_length()"), ("Found", "Found.bit_length()"),
                              ("[first, *Found]", "Found.copy()"), ('{"x": item, **Found}', "Found.copy()")):
            with self.subTest(pattern=pattern):
                code = f"""def read(value):
    match value:
        case {pattern} if {call}:
            {call}
            Missing.make()
    {call}
Found.make()"""
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("Missing", 4, "receiver"), ("Found", 6, "receiver")])

    def test_python_annotation_only_targets_do_not_bind_values(self):
        for indent in ("", "    "):
            code = ("class Holder:\n" if indent else "") + "\n".join(indent + line for line in (
                "MissingType: int", "MissingType.make()", "Bound: int = 1", "Bound.make()",
                "Assigned = 1", "Assigned: int", "Assigned.make()"))
            self.assertEqual(check_config._decl_type_uses(code, "python"),
                             [("MissingType", 2 if indent else 1, "receiver")])

    def test_python_exception_bindings_end_at_the_handler(self):
        code = """Fault.make()
try:
    pass
except Exception as Fault:
    Fault.add_note("details")
    Alias = Fault
    items = [Fault.make() for _ in range(1)]
except ValueError as Other:
    Other.add_note("details")
    Fault.make()
Alias.make()
Fault.make()
Other.make()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [(name, line, "receiver") for line, name in
                          ((0, "Fault"), (9, "Fault"), (11, "Fault"), (12, "Other"))])

    def test_python_walrus_skips_only_comprehension_scopes(self):
        code = """import pathlib
items = [(Paths := pathlib) for _ in range(1)]
Paths.Path()
def load():
    nested = [[(Local := pathlib) for _ in range(1)] for Item in items]
    Local.Path()
    Item.Path()
Local.Path()
func = lambda: [(Inner := pathlib) for _ in range(1)]
Inner.Path()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Item", 6, "receiver"), ("Local", 7, "receiver"), ("Inner", 9, "receiver")])

    def test_python_imports_respect_nonlocal_and_global_lookup(self):
        code = """def outer():
    import pathlib as Paths
    def nested():
        nonlocal Paths
        return Paths.Path()
    def unrelated():
        global Paths
        return Paths.Path()
Paths.Path()"""
        self.assertEqual(check_config._decl_type_uses(code, "python"),
                         [("Paths", line, "receiver") for line in (7, 8)])

    def test_unicode_identifier_starts_and_typescript_continuations(self):
        for lang in ("python", "typescript"):
            for char in "\u2118\u212e" + ("\u309b\u309c" if lang == "typescript" else ""):
                with self.subTest(lang=lang, char=char):
                    code = (f"MissingType.{char}b()\nMissingType.a{char}b()\n"
                            f"obj.MissingType.{char}b()\nother.a{char}b()")
                    self.assertEqual(check_config._decl_type_uses(code, lang),
                                     [("MissingType", line, "receiver") for line in (0, 1)])

    def test_python_slice_steps_are_unqualified(self):
        for prefix in ("::", ":: ", "start::", "start:stop:"):
            with self.subTest(prefix=prefix):
                code = (f"data[{prefix}MissingType()]\ndata[{prefix}MissingType.make()]\n"
                        f"data[{prefix}obj.MissingType()]")
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("MissingType", 0, "ctor"), ("MissingType", 1, "receiver")])

    def test_python_from_imports_check_original_and_bind_alias(self):
        allow = '[language.python.stdlib]\nreason = "Standard library"\nnames = ["Path", "PurePath"]'
        for prefix in ("", "import os; ", "if True: "):
            for clause in ("Path as FilePath, PurePath as Pure", "(Path as FilePath,\n PurePath as Pure,)"):
                with self.subTest(prefix=prefix, clause=clause):
                    code = (prefix + "from pathlib import " + clause + "\n"
                            "file: FilePath = FilePath()\nPure.make()\n"
                            "def f(): from lib import MissingType as Local; Local()\nLocal()")
                    findings, _ = self.scan_targets("python", "source", (), (code,), "", allow)
                    self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                          [("K1", "MissingType", "import"), ("K1", "Local", "ctor")])

    def test_python_constructor_qualification_uses_significant_token(self):
        for gap in ("", " ", "\n    ", "  # note\n    ", "\\\n    "):
            with self.subTest(gap=gap):
                code = (f'import http.client as Client\n(Client.{gap}HTTPConnection("example.org"))\n'
                        '[MissingType()]\nMissingType()')
                self.assertEqual(check_config._decl_type_uses(code, "python"),
                                 [("MissingType", code.count("\n") - 1, "ctor"),
                                  ("MissingType", code.count("\n"), "ctor")])

    def test_python_compound_imports_bind_only_module_names_in_scope(self):
        for statement in ("import pathlib as Paths", "import os, pathlib as Paths",
                          "import os; import pathlib as Paths", "import os, Paths.submodule",
                          "from os import path; import pathlib as Paths",
                          "import os, pathlib as Paths, sys", "import os, \\\n    pathlib as Paths"):
            with self.subTest(statement=statement):
                code = statement + "\nPaths.Path()"
                findings, _ = self.scan_targets("python", "source", (), (code,), "")
                self.assertEqual(findings, [])
        for statement in ("import Paths as Alias", "import os, Paths as Alias", "import os; import Paths as Alias"):
            with self.subTest(statement=statement):
                code = statement + "\nAlias.Path()\nPaths.Path()"
                findings, _ = self.scan_targets("python", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Paths")])

    def test_static_calls_ignore_trivia_after_member_access(self):
        for lang, declaration in (("typescript", "class Factory { static Make() {} }"),
                                  ("typescript", "import * as Factory from './lib';"),
                                  ("swift", "struct Factory { static func Make() {} }")):
            for gap in ("", " ", " /* note */ ", " /* a long comment between tokens */\n "):
                with self.subTest(lang=lang, declaration=declaration, gap=gap):
                    code = f"{declaration}\nFactory.{gap}Make()\nMissingType.{gap}Make()\nMake()"
                    findings, _ = self.scan_targets(lang, "source", (), (code,), "")
                    self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                          [("K1", "MissingType"), ("K1", "Make")])
        for operator in (".", "?.", "::"):
            code = f"Factory{operator} /* note */ Make()\nMake()"
            calls = list(check_config._decl_constructor_calls(check_config._decl_clean(code, "kotlin"),
                                                              r"[A-Z]\w*", "kotlin"))
            self.assertEqual([match.start() for match, _ in calls], [code.rindex("Make")])

    def test_qualified_constructor_sources_do_not_exempt_other_receivers(self):
        allow = '[target.source.framework]\nreason = "Framework type"\nnames = ["Framework.View"]'
        code = "Framework.View()\nFramework.Make()\nMissingType.View()"
        findings, _ = self.scan_targets("swift", "source", (), (code,), "", allow)
        self.assertCountEqual([(f["name"], f["context"]) for f in findings],
                              [("Framework", "receiver"), ("MissingType", "receiver")])
        template = """sealed interface {Screen}UiState {
    data class Failed(val message: String) : {Screen}UiState
    class Helper
}
class Other : {Screen}UiState"""
        code = """OrderUiState.Failed("message")
OrderUiState.Make()
OrderUiState.Helper()
OrderUiState.Other()
MissingType.Failed("message")"""
        findings, _ = self.scan_targets("kotlin", "source", (), (template, code), "")
        self.assertCountEqual([(f["name"], f["context"]) for f in findings],
                              [("OrderUiState", "receiver")] * 3 + [("MissingType", "receiver")])

    def test_kotlin_static_calls_skip_balanced_type_arguments(self):
        for arg in ("String", "Container<String>", "Container<Container<String>>"):
            with self.subTest(arg=arg):
                code = f"MissingType.make<{arg}>()"
                declarations = ("class Container<T>",)
                findings, _ = self.scan_targets("kotlin", "source", (), (*declarations, code), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [("K1", "MissingType", "receiver")])
                findings, _ = self.scan_targets("kotlin", "source", (), (*declarations, "object MissingType", code), "")
                self.assertEqual(findings, [])

    def test_typescript_conditional_arguments_do_not_add_bases(self):
        declarations = "interface Reader { read(): void; } interface Wrapper<T> {}"
        for arg in ("{ data: string }", "{ data: string } extends Reader ? string : number",
                    "Array<{ data: string } extends Reader ? string : number>"):
            with self.subTest(arg=arg):
                code = (f"class Good implements Wrapper<{arg}> {{}}\n"
                        f"class Bad implements Wrapper<{arg}>, Reader {{}}")
                findings, _ = self.scan_targets("typescript", "source", (), (declarations, code), "")
                self.assertEqual([(f["kind"], f["context"]) for f in findings], [("K2", "Bad conforms to Reader")])

    def test_typescript_checks_every_heritage_entry(self):
        declarations = "interface Parent<T> {} interface Wrapper<T> {}"
        for header, base in (("interface Hooks extends", "Parent<string>"),
                             ("interface Hooks extends", "Parent<{ id: string }>"),
                             ("class Hooks implements", "Wrapper<{data:string}>")):
            for bases in (f"{base}, MissingType", f"MissingType, {base}"):
                with self.subTest(header=header, bases=bases):
                    code = f"{header} {bases} {{ onLoad?(): MissingReturn; }}"
                    findings, _ = self.scan_targets("typescript", "source", (), (declarations, code), "")
                    self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                          [("K1", "MissingType"), ("K1", "MissingReturn")])
                    valid = (declarations, "interface MissingType {}", code.replace("MissingReturn", "void"))
                    findings, _ = self.scan_targets("typescript", "source", (), valid, "")
                    self.assertEqual(findings, [])

    def test_typescript_static_calls_skip_balanced_type_arguments(self):
        for receiver, method in (("MissingType", "make"), ("Local$missing", "make"), ("MissingType", "$make")):
            for arg in ("string", "Array<string>", "Array<(x: string) => Array<string>>"):
                with self.subTest(receiver=receiver, method=method, arg=arg):
                    code = f"{receiver}.{method}<{arg}>();"
                    findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [("K1", receiver, "receiver")])
                    findings, _ = self.scan_targets("typescript", "source", (), (f"class {receiver} {{}}", code), "")
                    self.assertEqual(findings, [])

    def test_typescript_default_type_parameters_preserve_declarations(self):
        for params in ("T = string", "T extends Array<string> = Array<string>", "T = () => void, U = T"):
            with self.subTest(params=params):
                code = f"""interface Spec<{params}> {{ read(): void; }}
class Bad<{params}> implements Spec {{}}
class Known<{params}> implements Spec {{ read() {{}} }}
let item: Known;
type Alias<{params}> = Known;
let other: Alias;"""
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["context"]) for f in findings],
                                 [("K2", "Bad conforms to Spec")])

        comparisons = """interface Spec { read(): void; }
class Good implements Spec {
    first = a < b
    read = () => 1
    last = c > d
}"""
        findings, _ = self.scan_targets("typescript", "source", (), (comparisons,), "")
        self.assertEqual(findings, [])

    def test_typescript_alias_assignment_follows_balanced_bounds(self):
        for bound in ("string", "Array<string>", "(x: string) => string", "<U>(x: U) => U"):
            with self.subTest(bound=bound):
                code = f"type Task<T extends {bound}> = T;\nlet x: Task<string[]>;"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        for code, name in (("type Task<T extends Array<MissingType>> = T; let x: Task<string[]>;", "MissingType"),
                           ("import type Task from './reader'; let x: Task<string[]>;", "Task")):
            with self.subTest(code=code):
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", name)])

    def test_typescript_heritage_skips_balanced_arguments(self):
        for header, method in (
            ("interface Hooks extends Parent<{ id: string }>", "onLoad?"),
            ("interface Hooks extends Parent<{ id: string }>", "onLoad"),
            ("interface Hooks extends Parent<string>", "onLoad?"),
            ("interface Hooks extends Parent<Array<{ id: string; fn: () => number }>>", "onLoad?"),
            ("class Hooks implements Parent<{ id: string }>", "onLoad?"),
        ):
            with self.subTest(header=header, method=method):
                code = f"interface Parent<T> {{}}\n{header} {{\n    {method}(): MissingType;\n}}"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "MissingType")])
                hooks = next(d for d in check_config._decl_parse(code, "typescript") if d.name == "Hooks")
                self.assertIn("onLoad", hooks.members)

    def test_typescript_dollar_identifiers_resolve_as_whole_names(self):
        for name in ("Local", "Local$id", "$Local", "Local$"):
            with self.subTest(name=name):
                code = f"class {name} {{}}\nconst ok = new {name}();"
                findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                self.assertEqual(findings, [])
        for use in ("new NAME()", "NAME()", "NAME<string>()", "NAME.make$one()", "NAME.$load()",
                    "let x: NAME", "let x: Array<NAME>", "class Child extends NAME {}",
                    "import { NAME } from 'mod'", "import NAME from 'mod'",
                    "import { NAME as $Renamed } from 'mod';\nnew $Renamed()"):
            for name in ("Local$missing", "$Local"):
                with self.subTest(use=use, name=name):
                    code = "class Local {}\n" + use.replace("NAME", name) + ";"
                    findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
                    self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", name)])
                    declared = f"class {name} {{}}\n" + use.replace("NAME", name) + ";"
                    findings, _ = self.scan_targets("typescript", "source", (), (declared,), "")
                    self.assertEqual(findings, [])

    def test_object_values_and_suite_bodies_are_not_annotations(self):
        for lang, code in (
            ("typescript", "function read(mask: number, ExtraBits: number) {\n"
             "  const value = { bits: mask | ExtraBits }; return { nested: value };\n}"),
            ("typescript", "type Box<T = string> = { value: T | string };"),
            ("typescript", "interface Hooks { onLoad?(): string; }"),
            ("typescript", "type Choose<T> = T extends <Item>(x: Item) => Item ? string : number;"),
            ("typescript", "type Choose<Input> = Input extends <Item>(x: Item) => Item ? Input : never;"),
            ("typescript", "type Choose<Input> = Input extends (x: string) => string ? Input : never;"),
            ("typescript", "type Mapper = <Item>(x: Item) => Item extends number ? Item : never;"),
            ("typescript", "type Mapper = <Item>(x: Item) => { id: Item }\n | Item;"),
            ("typescript", "type Mapper = <$Item>(value: $Item) => $Item;"),
            ("typescript", "type Mapper = Array<<Item>(x: Item) => Item>;"),
            ("typescript", "import * as $Local from 'mod';\n$Local.load();"),
            ("typescript", "const local$Thing = () => 1; local$Thing();"),
            ("typescript", "class Hooks { value = mask ? (mask) : mask | ExtraBits; }"),
            ("typescript", "type Select<T> = T extends { id?: string; } ? string : number;"),
            ("typescript", "function read(mask: number, ExtraBits: number) {\n"
             "  return mask ? (mask) : mask | ExtraBits;\n}"),
            ("typescript", "function read(mask: number, ExtraBits: number) {\n"
             "  return mask ? 0 : mask | ExtraBits;\n}"),
            ("typescript", "function read<T extends number>(mask: T, ExtraBits: number) {\n"
             "  return mask ? 'ok' : mask | ExtraBits;\n}"),
            ("typescript", "function read(mask: number, ExtraBits: number) {\n"
             "  return mask ? { bits: mask | ExtraBits } : {};\n}"),
            ("python", "def read(mask, ExtraBits):\n    return mask[0:1 | ExtraBits]"),
            ("python", "def read(mask, ExtraBits):\n    return {'bits': mask | ExtraBits}"),
            ("python", "def read(mask, ExtraBits):\n    mask | ExtraBits"),
        ):
            with self.subTest(code=code):
                findings, _ = self.scan_targets(lang, "source", (), (code,), "")
                self.assertEqual(findings, [])

    def scan_targets(self, lang, sdk, apps, sdk_examples, app_example, allow="", inventory="", key="example", files=None):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def write(relative, content):
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")

            write(check_config.REGISTRY_FILE, "".join(
                f'[targets.{target}]\nstatus = "active"\nlanguages = ["{lang}"]\n'
                for target in (sdk, *apps)
            ))
            write("_cross_target/design-rules/dependencies.toml", "[dependency_flow.edges]\n"
                  + "".join(f'{target} = ["{sdk}"]\n' for target in apps))
            write(check_config.DECLARATIONS_ALLOW_FILE, allow)
            for relative, content in (files or {}).items():
                write(relative, content)
            if inventory:
                write(check_config.DECLARATIONS_STACK_DATA_ROOT + "/product/contracts/contract-inventory.toml",
                      inventory)
            examples = {sdk: sdk_examples, **dict.fromkeys(apps, (app_example,))}
            for target, snippets in examples.items():
                for index, code in enumerate(snippets):
                    write(f"{target}/code-structures/{lang}/example-{index}.toml",
                          code if key is None else f'{key} = """\n{code}\n"""\n')
            return check_config._decl_scan(check_config.Context(root, stack_root=root))

    def test_worked_rust_declarations_are_checked_and_local_to_the_named_target(self):
        inventory = '[examples.rust]\nrust-sdk = """\npub struct LocalRecord { value: MissingType }\n"""\n'
        code = "fn receive(input: Result<String, LocalRecord>) {}"
        findings, stats = self.scan_targets("rust", "rust-sdk", ("desktop",), (code,), code, inventory=inventory)
        self.assertCountEqual([(f["target"], f["name"]) for f in findings],
                              [("rust-sdk", "MissingType"), ("desktop", "LocalRecord")])
        self.assertTrue(any(key[:4] == ("rust-sdk", "LocalRecord", "rust", "data")
                            for key in stats["accepted"]))

    def test_inherited_requirements_keep_properties_and_methods_distinct(self):
        cases = (
            ("kotlin", """interface Reader { val size: Int; fun read() }
interface Middle : Reader
interface Leaf : Middle
open class Base { fun read() {} }""",
             "class Good(override val size: Int) : Base(), Leaf",
             "class Bad : Leaf { fun size() {}; val read: Int = 0 }"),
            ("swift", """protocol Reader { var size: Int { get }; func read() }
protocol Middle: Reader {}
protocol Leaf: Middle {}
class Base { func read() {} }""",
             "class Good: Base, Leaf { let size: Int = 0 }",
             "struct Bad: Leaf { func size() {}; let read: Int = 0 }"),
        )
        for lang, sdk, good, bad in cases:
            with self.subTest(lang=lang):
                findings, _ = self.scan_targets(lang, lang + "-sdk", (lang + "-app",), (sdk,), good + "\n" + bad)
                self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                      [("K2", name, "Bad conforms to Reader") for name in ("size", "read")])

    def test_nested_owners_keep_the_full_lexical_path(self):
        for lang, method in (("kotlin", "fun"), ("swift", "func")):
            code = f"""class One {{ class Box {{ class A {{}}; class Item {{ {method} read() {{}} }} }} }}
class Two {{
    class Box {{ class B {{}}; class Item {{ {method} write() {{}} }} }}
    {method} use(a: Box.A, b: Box.B) {{}}
}}
{method} access(x: Two.Box.Item) {{ x.read(); x.write() }}"""
            findings, stats = self.scan_targets(lang, "source", (), (code,), "")
            self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Two.Box.A"), ("K3", "read")])
            self.assertEqual(stats["k3_member_checked"], 2)

    def test_nested_aliases_and_multiline_type_positions(self):
        for lang, contract, method in (("swift", "protocol", "func"), ("kotlin", "interface", "fun")):
            code = f"""class Box {{ {contract} Reader {{ {method} read() }} }}
typealias Alias = Box.Reader
typealias Other = Box.Missing
{contract} Scope {{}}
class Bad: Scope, Alias, AbsentType {{}}
{method} use(x:
  MissingType) {{}}"""
            findings, stats = self.scan_targets(lang, "source", (), (code,), "")
            self.assertEqual(stats["k2_checked"], 1)
            self.assertCountEqual([(f["kind"], f["name"]) for f in findings],
                                  [("K1", "Box.Missing"), ("K1", "AbsentType"), ("K1", "MissingType"), ("K2", "Bad")])

    def test_kotlin_import_aliases_and_escaped_properties(self):
        definitions = "class Box { class Item {} }\ninterface Reader { val \u0060size\u0060: Int }"
        code = """import fixtures.Box as Crate
import fixtures.Reader as ReaderAlias
class Bad: ReaderAlias {}
fun use(x: Crate.Item, y: Crate.Absent) {}"""
        findings, stats = self.scan_targets("kotlin", "source", (), (definitions, code), "")
        self.assertEqual(stats["k2_checked"], 1)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Box.Absent"), ("K2", "Bad")])

    def test_swift_enum_cases_and_nested_metatypes(self):
        code = """enum Box { case One, Two
struct Good {} }
let value: Box.Good.Type = Box.Good.self
use(x: Box.One, y: Box.Two)"""
        findings, _ = self.scan_targets("swift", "source", (), (code,), "")
        self.assertEqual(findings, [])

    def test_qualified_constructor_labels(self):
        for lang, code in (("swift", "struct Box { struct Good { let alpha: Int } }\nBox.Good(bad: 1)"),
                           ("kotlin", "class Box { class Good(val alpha: Int) }\nBox.Good(bad = 1)")):
            findings, _ = self.scan_targets(lang, "source", (), (code,), "")
            self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "bad")])

    def test_excerpt_members_match_structured_methods_and_exported_operations(self):
        files = {"rust-sdk/design-rules/presentation/exports.toml": '[returns]\nclose_file = "none"\n',
                 "kotlin-sdk/code-structures/kotlin/handler.toml":
                     'example = "// excerpt\\nclass Handler { ... }"\n[[methods.common]]\nname = "handle"\n'}
        code = """interface Core {
    // ... one per rust-sdk export ...
    fun start()
}
fun use(core: Core, handler: Handler) {
    core.closeFile(); core.notExported()
    handler.handle(); handler.missing()
}"""
        findings, stats = self.scan_targets("kotlin", "rust-sdk", ("kotlin-sdk",), (), code, files=files)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "notExported"), ("K3", "missing")])
        self.assertEqual(stats["k3_member_checked"], 4)

    def test_excerpt_skips_conformance_only(self):
        code = """// excerpt
protocol Reader { func read() }
struct Record: Reader { let code: Int }
let item: Record = Record(wrong: 0)
item.absent"""
        findings, _ = self.scan_targets("swift", "source", (), (code,), "")
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "wrong"), ("K3", "absent")])

    def test_python_escaped_and_physical_newlines_in_annotations(self):
        code = 'field: """tuple[\\n\\\n    MissingType,\\\n    MissingType]"""'
        content = "code = " + "'" * 3 + "\n" + code + "\n" + "'" * 3
        findings, _ = self.scan_targets("python", "source", (), (content,), "", key=None)
        self.assertEqual([(f["name"], f["line"]) for f in findings], [("MissingType", 3), ("MissingType", 4)])

    def test_unqualified_receiver_prefers_its_enclosing_type(self):
        for lang, method, param in (("swift", "func", "_ w"), ("kotlin", "fun", "w")):
            code = f"""class One {{ class Widget {{ {method} read() {{}} }} }}
class Two {{
    class Widget {{ {method} write() {{}} }}
    {method} use({param}: Widget) {{ w.write(); w.read() }}
}}"""
            findings, stats = self.scan_targets(lang, "source", (), (code,), "")
            self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "read")])
            self.assertEqual(stats["k3_member_checked"], 2)

    def test_nested_variant_keeps_its_parameterized_owner(self):
        code = """sealed interface {Screen}UiEffect {
    data class OpenLoan(val loanId: Int) : {Screen}UiEffect
}
fun use(effect: {Screen}UiEffect) {
    when (effect) {
        is {Screen}UiEffect.OpenLoan -> { effect.loanId; effect.other }
    }
}"""
        findings, stats = self.scan_targets("kotlin", "source", (), (code,), "", key="body")
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "other")])
        self.assertEqual(stats["k3_member_checked"], 2)

    def test_excerpt_nested_receivers_still_check_members(self):
        code = """// excerpt
sealed interface Event {
    data class Ready(val message: String) : Event
}
fun use(e: Event.Ready) { e.message; e.other }"""
        for key in ("example", "body"):
            with self.subTest(key=key):
                findings, stats = self.scan_targets("kotlin", "source", (), (code,), "", key=key)
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "other")])
                self.assertEqual(stats["k3_member_checked"], 2)

    def test_qualified_protocol_requires_its_methods(self):
        for lang, contract, method in (("swift", "protocol", "func"), ("kotlin", "interface", "fun")):
            code = f"""class Box {{ {contract} Reader {{ {method} read() }} }}
class Bad: Box.Reader {{ {method} other() {{}} }}"""
            findings, stats = self.scan_targets(lang, "source", (), (code,), "")
            self.assertEqual(stats["k2_checked"], 1)
            self.assertEqual([(f["name"], f["context"]) for f in findings], [("read", "Bad conforms to Box.Reader")])

    def test_nested_parameter_types_require_declared_members(self):
        for lang, method in (("swift", "func"), ("kotlin", "fun")):
            code = f"class Box {{ class Present {{}} }}\n{method} use(a: Box.Present, b: Box.Missing) {{}}"
            findings, _ = self.scan_targets(lang, "source", (), (code,), "")
            self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Box.Missing")])

    def test_swift_extension_does_not_declare_a_missing_nested_type(self):
        code = "struct Box {}\nextension Box.Missing {}"
        findings, _ = self.scan_targets("swift", "source", (), (code,), "")
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K1", "Box.Missing")])

    def test_swift_protocol_extension_supplies_a_default(self):
        types = "protocol Reader { func read() }\nstruct Good: Reader {}"
        extension = "extension Reader { func read() {} }"
        for snippets in ((types, extension), (extension, types)):
            findings, stats = self.scan_targets("swift", "source", (), snippets, "")
            self.assertEqual(findings, [])
            self.assertEqual(stats["k2_checked"], 1)

    def test_swift_split_static_modifier_cannot_implement_instance_method(self):
        for modifier in ("static", "class", "static\npublic"):
            code = "protocol Reader { func read() }\nclass Bad: Reader { " + modifier + "\nfunc read() {} }"
            findings, _ = self.scan_targets("swift", "source", (), (code,), "")
            self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "read")])

    def test_kotlin_modifiers_before_annotations_preserve_methods(self):
        code = """interface Reader { public @Deprecated("old") fun read() }
class Good: Reader { override @Deprecated("old") fun read() {} }
class Bad: Reader { fun other() {} }"""
        findings, _ = self.scan_targets("kotlin", "source", (), (code,), "")
        self.assertEqual([(f["name"], f["context"]) for f in findings], [("read", "Bad conforms to Reader")])

    def test_python_factory_identity_is_captured_before_the_next_element(self):
        for before, after, expected in (("Factory", "dict", []), ("dict", "Factory", [("WidgetItem", "import")])):
            provider = (f"from typing import TypeVar as Factory\nTypeVar = {before}\n"
                        f"def reset():\n    global TypeVar\n    TypeVar = {after}\n"
                        'WidgetItem, other = TypeVar("WidgetItem"), reset()')
            consumer = "from schema import WidgetItem"
            findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
            self.assertEqual([(f["name"], f["context"]) for f in findings], expected)

    def test_python_annotation_continuation_retains_physical_lines(self):
        code = 'field: """tuple[\\\n    FirstMissing,\n    SecondMissing]"""'
        content = "code = '''\n" + code + "\n'''"
        findings, _ = self.scan_targets("python", "source", (), (content,), "", key=None)
        self.assertEqual([(f["name"], f["line"]) for f in findings], [("FirstMissing", 3), ("SecondMissing", 4)])

    def test_nested_conformers_with_same_leaf_have_separate_members(self):
        for lang, contract, method in (("swift", "protocol", "func"), ("kotlin", "interface", "fun")):
            with self.subTest(lang=lang):
                code = f"""{contract} Reader {{ {method} read() }}
class One {{ class Widget : Reader {{ {method} read() {{}} }} }}
class Two {{ class Widget : Reader {{ {method} other() {{}} }} }}"""
                findings, _ = self.scan_targets(lang, "source", (), (code,), "")
                self.assertEqual([(f["name"], f["line"], f["context"]) for f in findings],
                                 [("read", 4, "Two.Widget conforms to Reader")])

    def test_nested_classes_resolve_their_own_protocols(self):
        for lang, contract, method in (("swift", "protocol", "func"), ("kotlin", "interface", "fun")):
            with self.subTest(lang=lang):
                code = f"""class One {{ {contract} Reader {{ {method} read() }}
class Widget : Reader {{ {method} read() {{}} }} }}
class Two {{ {contract} Reader {{ {method} write() }}
class Widget : Reader {{ {method} read() {{}} }} }}"""
                findings, _ = self.scan_targets(lang, "source", (), (code,), "")
                self.assertEqual([(f["name"], f["context"]) for f in findings],
                                 [("write", "Two.Widget conforms to Two.Reader")])

    def test_swift_static_and_instance_methods_are_distinct_requirements(self):
        code = """protocol Reader { func read() }
protocol Factory { static func make() }
class Wrong : Reader { static func read() {} }
class Other : Reader { class func read() {} }
class Bad : Factory { func make() {} }
class Good : Factory { class func make() {} }"""
        findings, _ = self.scan_targets("swift", "source", (), (code,), "")
        self.assertEqual([(f["name"], f["line"], f["member_kind"]) for f in findings],
                         [("read", 4, "method"), ("read", 5, "method"), ("make", 6, "static method")])

    def test_swift_extensions_supply_members_and_introduce_conformances(self):
        types = "protocol Reader { func read() }\nstruct Good: Reader {}\nstruct Bad {}"
        extensions = "extension Good { func read() {} }\nextension Bad: Reader {}"
        findings, _ = self.scan_targets("swift", "source", (), (types, extensions), "")
        self.assertEqual([(f["kind"], f["line"], f["context"]) for f in findings],
                         [("K2", 3, "Bad conforms to Reader")])

    def test_kotlin_annotations_keep_requirements_and_overrides(self):
        code = """interface Reader { @Deprecated("old") fun read() }
class Good : Reader { @Deprecated("old") override fun read() {} }
class Bad : Reader { fun other() {} }"""
        findings, _ = self.scan_targets("kotlin", "source", (), (code,), "")
        self.assertEqual([(f["name"], f["context"]) for f in findings], [("read", "Bad conforms to Reader")])

    def test_kotlin_default_bodies_continue_on_following_lines(self):
        code = """interface Reader {
    val size: Int
        get() = 0
    fun count(): Int
        = 0
    fun offset():
        Int = 1
    fun read()
}
class Good : Reader { override fun read() {} }
class Bad : Reader { fun other() {} }"""
        findings, _ = self.scan_targets("kotlin", "source", (), (code,), "")
        self.assertEqual([(f["name"], f["context"]) for f in findings], [("read", "Bad conforms to Reader")])

    def test_typescript_missing_members_use_class_keyword_line(self):
        code = "interface Reader { read(): void; }\nclass Bad implements Reader\n{ other() {} }"
        findings, _ = self.scan_targets("typescript", "source", (), (code,), "")
        self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings], [("K2", "read", 3)])

    def test_missing_members_are_reported_at_each_conformer_declaration(self):
        for lang, contract, method in (("swift", "protocol", "func"), ("kotlin", "interface", "fun")):
            with self.subTest(lang=lang):
                code = f"""{contract} Reader {{ {method} read() }}
class First : Reader
{{ {method} other() {{}} }}
class Second : Reader {{ {method} other() {{}} }}"""
                findings, _ = self.scan_targets(lang, "source", (), (code,), "")
                self.assertEqual([(f["kind"], f["name"], f["line"]) for f in findings],
                                 [("K2", "read", 3), ("K2", "read", 5)])

    def test_structured_properties_and_metadata_are_not_methods(self):
        ctx = mock.Mock()
        ctx.toml = {ctx.path.return_value: {
            "metadata": {"name": "unrelated"},
            "properties": {"size": {"name": "size"}},
            "methods": {"common": [{"name": "read"}]},
        }}
        self.assertEqual(check_config._decl_structured_members(ctx, "reader.toml"),
                         {("size", "property"), ("read", "method")})

    def test_kotlin_inherited_defaults_satisfy_only_the_matching_requirement(self):
        sdk = """interface Reader { fun read(); val size: Int }
interface DefaultReader : Reader { override fun read() {} }
interface Leaf : DefaultReader, Reader"""
        app = """class Good(override val size: Int) : Leaf
class Bad(size: Int) : Leaf { val other: Int = 0 }"""
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                         [("K2", "size", "Bad conforms to Reader")])

    def test_abstract_override_removes_only_the_redeclared_default(self):
        sdk = """interface Reader { fun read() {}; fun keep() {} }
interface Middle : Reader { abstract override fun read() }
interface Leaf : Middle, Reader
interface Restored : Middle { override fun read() {} }"""
        app = """class Good : Leaf { override fun read() {} }
class AlsoGood : Restored
class Bad : Leaf { fun other() {} }"""
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "read")])
        self.assertIn("Bad conforms to Middle", findings[0]["context"])

    def test_kotlin_generic_interface_methods_are_required(self):
        sdk = "interface Reader { fun <Element> read(item: Element) }"
        app = """class Good : Reader { override fun <Element> read(item: Element) {} }
class Bad : Reader {}"""
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K2", "Bad")])

    def test_kotlin_abstract_class_and_multiline_generic_defaults(self):
        sdk = """interface Reader {
    fun <Element> read(
        item: Element
    ) {}
    fun <
        Element,
        Result : Any
    >
    save(item: Element): Result
}
abstract class Base : Reader { abstract override fun <Element> read(item: Element) }"""
        app = """class Direct : Reader { override fun <Element, Result : Any> save(item: Element): Result = TODO() }
class Missing : Base() { val other = 1 }
class Good : Base() {
    override fun <Element, Result : Any> save(item: Element): Result = TODO()
    override fun <Element> read(item: Element) {}
}"""
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K2", name, "Missing conforms to Reader") for name in ("read", "save")])

    def test_typescript_required_properties_and_callable_implementations(self):
        sdk = "interface Reader { read(): number, reset(): void, size: number, extra?: string }"
        app = """class Good implements Reader {
    read = () => 1
    constructor(public readonly size: number, readonly reset: () => void) {}
}
class Compact implements Reader { constructor(public size: number) {} read() { return 1 } reset() {} }
class Missing implements Reader { read(): number { return 1 } }
class Optional implements Reader {
    size = 1
    read?(): number
    reset: () => void = () => {}
}"""
        findings, _ = self.scan_targets("typescript", "react-web", ("desktop",), (sdk,), app)
        self.assertCountEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                              [("K2", "reset", "Missing conforms to Reader"),
                               ("K2", "size", "Missing conforms to Reader"),
                               ("K2", "read", "Optional conforms to Reader")])

    def test_typescript_implements_requires_non_optional_methods(self):
        sdk = """interface Reader { read(): string; reset?(): void }
interface Child extends Reader {}
class Parent { read(): string { return value } }"""
        app = """class Good implements Reader { public read(): string { return value } }
class Inherited extends Parent implements Child {}
class Bad implements Reader {}
class Wrong implements Child { static read(): string { return value } }"""
        findings, _ = self.scan_targets("typescript", "react-web", ("desktop",), (sdk,), app)
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K2", "Bad conforms to Reader"), ("K2", "Wrong conforms to Reader")])

    def test_complete_kotlin_class_without_properties_still_checks_members(self):
        sdk = "class MyBox(input: Int)"
        app = "fun read(box: MyBox) { MyBox(input = 1); box.input; box.wrong }"
        findings, stats = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "input"), ("K3", "wrong")])
        self.assertEqual(stats["k3_ctor_checked"], 1)

    def test_kotlin_extension_calls_require_the_right_receiver_and_visibility(self):
        sdk = """class MyBox
class Other
fun MyBox.read() {}
private fun MyBox.hidden() {}
fun use(box: MyBox) { box.hidden() }"""
        app = "fun use(box: MyBox, other: Other) { box.read(); box.hidden(); other.read() }"
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertCountEqual([(f["target"], f["kind"], f["context"]) for f in findings],
                              [("kotlin-app", "K3", "box.hidden (MyBox)"),
                               ("kotlin-app", "K3", "other.read (Other)")])

    def test_kotlin_generic_lambda_and_scoped_extension_calls(self):
        sdk = """class MyBox
fun <Element> MyBox.read(x: Element) {}
fun MyBox.observe(block: () -> Unit) {}
private fun MyBox.hidden() {}
class Host {
    fun MyBox.local() {}
    fun inside(box: MyBox) { box.local(); box.hidden() }
}
fun outside(box: MyBox) { box.local() }"""
        other = "fun test(box: MyBox) { box.hidden() }"
        app = """fun use(box: MyBox) {
    box.read<Int>(1); box.observe { }; box.local()
    box.read
}"""
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk, other), app)
        self.assertCountEqual([(f["target"], f["kind"], f["name"]) for f in findings],
                              [("kotlin-sdk", "K3", "local"), ("kotlin-sdk", "K3", "hidden"),
                               ("kotlin-app", "K3", "local"), ("kotlin-app", "K3", "read")])

    def test_kotlin_comparison_in_constructor_default_keeps_later_parameters(self):
        sdk = "class MyBox(val flag: Boolean = 1 < 2, val value: Int)"
        app = "fun use(box: MyBox) { MyBox(value = 1); box.value; MyBox(wrong = 1) }"
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "wrong")])

    def test_comparisons_and_nested_type_arguments_preserve_constructor_labels(self):
        sdk = "class MyBox<Element>(val flag: Boolean, val value: Element)"
        app = """val a = MyBox(flag = a < b, wrong = 2)
val b = MyBox<Map<String, Int>>(wrong = mapOf())
val c = MyBox(flag = a<b, wrong = c > d)
val d = MyBox<Map<String, Int>>(flag = a < b, value = mapOf<String, Int>())"""
        findings, stats = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "wrong")] * 3)
        self.assertEqual(stats["k3_ctor_checked"], 1)

    def test_inferred_swift_properties_satisfy_protocols_and_member_access(self):
        sdk = """protocol Count { var size: Int { get }; var total: Int { get set } }
struct MyBox: Count { let size = 2; var total = 3 }"""
        app = "func read(_ box: MyBox) { _ = box.size; _ = box.total; _ = box.wrong }"
        findings, stats = self.scan_targets("swift", "swift-sdk", ("swift-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "wrong")])
        self.assertEqual(stats["k3_member_checked"], 3)

    def test_swift_static_and_defaulted_constants_are_not_initializer_parameters(self):
        sdk = """protocol Count { var size: Int { get } }
struct StaticBox: Count { static let size = 1 }
struct FixedBox: Count { let size = 1; var other = 2 }"""
        app = """func use(box: StaticBox) {
    _ = box.size
    _ = StaticBox(size: 2)
    _ = FixedBox(size: 2)
    _ = FixedBox(other: 2)
}"""
        findings, _ = self.scan_targets("swift", "swift-sdk", ("swift-app",), (sdk,), app)
        self.assertCountEqual([(f["kind"], f["context"]) for f in findings],
                              [("K2", "StaticBox conforms to Count"), ("K3", "box.size (StaticBox)"),
                               ("K3", "StaticBox(size:)"), ("K3", "FixedBox(size:)")])

    def test_swift_labeled_tuple_in_generic_constructor(self):
        sdk = "struct Record<Value> { let value: Value }"
        app = "let record = Record<(a: Int, b: Int)>(wrong: (1, 2))"
        findings, _ = self.scan_targets("swift", "swift-sdk", ("swift-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "wrong")])

    def test_typed_receivers_across_lines_and_underscore_labels(self):
        cases = (
            ("kotlin", "class MyBox(val _value: Int)", """fun read(box: MyBox) {
    val a = MyBox(_value = 1)
    val b = MyBox(_bad = 2)
    box
        ._value
    box
        .wrong
}"""),
            ("swift", "struct MyBox { let _value: Int }", """func read(_ box: MyBox) {
    let a = MyBox(_value: 1)
    let b = MyBox(_bad: 2)
    _ = box
        ._value
    _ = box
        .wrong
}"""),
        )
        for lang, sdk, app in cases:
            with self.subTest(lang=lang):
                findings, stats = self.scan_targets(lang, lang + "-sdk", (lang + "-app",), (sdk,), app)
                self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "_bad"), ("K3", "wrong")])
                self.assertEqual(findings[1]["line"] - findings[0]["line"], 4)
                self.assertEqual(stats["k3_ctor_checked"], 1)
                self.assertEqual(stats["k3_member_checked"], 2)

    def test_kotlin_backticked_constructor_labels(self):
        sdk = "class MyBox(val `when`: Int, val value: Int)"
        app = """val a = MyBox(`when` = 1, `value` = 2)
val b = `MyBox`(`when` = 1, `wrong` = 2)"""
        findings, stats = self.scan_targets("kotlin", "kotlin-sdk", ("kotlin-app",), (sdk,), app)
        self.assertEqual([(f["kind"], f["name"]) for f in findings], [("K3", "wrong")])
        self.assertEqual(stats["k3_ctor_checked"], 1)

    def test_swift_environment_modifier_is_limited_to_view_method_calls(self):
        sdk = """struct MyBox { let value: Int }
struct MyScreen: View { let value: Int }"""
        app = """func read(_ box: MyBox, _ screen: MyScreen) {
    _ = screen
        .environment(key, value)
    _ = box
        .environment(key, value)
    _ = screen.environment
}"""
        allow = '[language.swift.swiftui]\nreason = "SwiftUI views"\nnames = ["View"]\n'
        findings, stats = self.scan_targets("swift", "swift-sdk", ("swift-app",), (sdk,), app, allow)
        self.assertEqual([(f["kind"], f["context"]) for f in findings],
                         [("K3", "box.environment (MyBox)"), ("K3", "screen.environment (MyScreen)")])
        self.assertEqual(stats["k3_member_checked"], 3)

    def test_swift_private_state_is_local_and_does_not_shadow_swiftui(self):
        apps = ("swift-app", "macos-app", "watchos-app")
        allow = "".join(
            f'[target.{target}.swiftui]\nreason = "SwiftUI property wrappers"\nnames = ["State"]\n'
            for target in apps
        )
        # Deliberately reference the SDK's qualified type to exercise K3's receiver lookup.
        app_example = """import SwiftUI
let local = State(initialValue: 0)
func readState(_ state: SdkStateSource.State) { _ = state.wrappedValue }
"""
        for modifier in ("private", "fileprivate"):
            with self.subTest(modifier=modifier):
                sdk_example = f"""package final class SdkStateSource {{
    {modifier} struct State: Sendable {{
        let value: Int
    }}
    private func makeState() -> State {{
        State(value: 1)
    }}
    private func readState(_ state: SdkStateSource.State) -> Int {{
        state.value
    }}
}}
"""
                findings, stats = self.scan_targets(
                    "swift", "swift-sdk", apps, (sdk_example,), app_example, allow
                )
                # The private nested type is unavailable to consumers; their
                # unqualified SwiftUI State still resolves through the allow list.
                self.assertCountEqual([(f["target"], f["kind"], f["name"]) for f in findings],
                                      [(target, "K1", "SdkStateSource.State") for target in apps])
                self.assertTrue(any(key[:4] == ("swift-sdk", "State", "swift", "template")
                                    for key in stats["accepted"]))
                for target in apps:
                    source = (target, "State", "swift", "allow", f"target.{target}.swiftui")
                    self.assertEqual(stats["accepted"].get(source), 1)
                self.assertEqual(stats["k3_ctor_checked"], 1)
                self.assertEqual(stats["k3_member_checked"], 1)

    def test_kotlin_private_helper_resolves_only_in_its_target(self):
        apps = ("kotlin-app", "wear-app")
        sdk_example = """private class Helper(val value: Int)
fun readHelper(): Int {
    val helper = Helper(value = 1)
    return helper.value
}
"""
        findings, stats = self.scan_targets(
            "kotlin", "kotlin-sdk", apps, (sdk_example,), "val helper = Helper(value = 1)"
        )
        self.assertEqual([(item["target"], item["kind"], item["name"]) for item in findings],
                         [(target, "K1", "Helper") for target in apps])
        self.assertEqual(stats["k3_ctor_checked"], 1)
        self.assertEqual(stats["k3_member_checked"], 1)

    def test_exported_types_remain_visible_in_dependencies(self):
        cases = (
            ("swift", "swift-sdk", "swift-app", "struct", ("public", "package", "internal", ""),
             "{ let value: Int }", "(value: 1)"),
            ("kotlin", "kotlin-sdk", "kotlin-app", "class", ("public", "internal", ""),
             "(val value: Int)", "(value = 1)"),
        )
        for lang, sdk, app, kind, modifiers, body, init in cases:
            with self.subTest(lang=lang):
                names = [f"{modifier.title()}Model" if modifier else "DefaultModel"
                         for modifier in modifiers]
                exported = "\n".join(f"{modifier} {kind} {name} {body}".lstrip()
                                     for modifier, name in zip(modifiers, names))
                # The same name can be declared by several templates in either order.
                sdk_examples = (f"private {kind} {names[1]} {body}", exported,
                                f"private {kind} {names[0]} {body}")
                binding = "let" if lang == "swift" else "val"
                app_example = "\n".join(f"{binding} model{index} = {name}{init}"
                                        for index, name in enumerate(names))
                findings, stats = self.scan_targets(lang, sdk, (app,), sdk_examples, app_example)
                self.assertEqual(findings, [])
                self.assertEqual(stats["k3_ctor_checked"], len(names))

    def test_kotlin_private_declarations_and_import_alias_are_target_local(self):
        sdk = '''import foo.Bar as LocalAlias
class Bar
private @Suppress("UNUSED") class Hidden(val x: Int)
@Composable private fun HiddenComp(x: Int) {}
private fun HiddenPlain(x: Int) {}
private @Composable fun HiddenAnnotated(x: Int) {}
val local: LocalAlias = Bar()
val hidden = Hidden(1)
fun draw() { HiddenComp(1); HiddenPlain(1); HiddenAnnotated(1) }
'''
        app = """val hidden = Hidden(1)
val local: LocalAlias = Bar()
fun draw() { HiddenComp(1); HiddenPlain(1); HiddenAnnotated(1) }"""
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",), (sdk,), app)
        self.assertCountEqual([(f["target"], f["kind"], f["name"]) for f in findings],
                              [("android-app", "K1", name) for name in
                               ("Hidden", "LocalAlias", "HiddenComp", "HiddenPlain", "HiddenAnnotated")])

    def test_rust_use_aliases_resolve_with_their_visibility(self):
        sdk = """pub struct Inner;
pub use crate::application::Inner as PublicAlias;
pub use crate::application::Inner
    as MultilineAlias;
use crate::application::Inner as LocalAlias;
pub use crate::{Inner as BracedAlias, nested::{Inner as NestedAlias}};
pub(crate) use crate::{Inner as RestrictedAlias};
fn local(_: LocalAlias, _: RestrictedAlias) {}
"""
        aliases = ("PublicAlias", "MultilineAlias", "BracedAlias", "NestedAlias", "LocalAlias", "RestrictedAlias")
        uses = check_config._decl_type_uses(sdk, "rust")
        self.assertEqual([name for name, _, context in uses if context == "import"], ["Inner"] * 6)
        self.assertFalse(any(context == "cast" for _, _, context in uses))
        app = "fn read(" + ", ".join("_: " + name for name in aliases) + ") {}"
        findings, _ = self.scan_targets("rust", "rust-sdk", ("rust-app",), (sdk,), app)
        self.assertCountEqual([(f["target"], f["kind"], f["name"]) for f in findings],
                              [("rust-app", "K1", name) for name in ("LocalAlias", "RestrictedAlias")])

    def test_rust_use_keeps_original_names_and_real_casts_visible(self):
        code = """use crate::{MissingSource as BoundAlias, OtherMissing};
use crate::utility as ModuleAlias;
fn read(x: BoundAlias, _: ModuleAlias) { let _ = x as MissingCast; }
"""
        self.assertCountEqual(check_config._decl_type_uses(code, "rust"), [
            ("MissingSource", 0, "import"), ("OtherMissing", 0, "import"),
            ("BoundAlias", 2, "type"), ("ModuleAlias", 2, "type"), ("MissingCast", 2, "cast"),
        ])
        self.assertEqual([decl.name for decl in check_config._decl_parse(code, "rust")], ["BoundAlias"])

    def test_rust_use_aliases_preserve_uniffi_declaration_sources(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            producer = "rust-sdk/code-structures/rust/presentation/"
            files = {
                check_config.REGISTRY_FILE: ('[targets.rust-sdk]\nstatus = "active"\nlanguages = ["rust"]\n'
                                             '[targets.kotlin-sdk]\nstatus = "active"\nlanguages = ["kotlin"]\n'),
                "_cross_target/design-rules/dependencies.toml": '[dependency_flow.edges]\nkotlin-sdk = ["rust-sdk"]',
                check_config.DECLARATIONS_ALLOW_FILE: "",
                producer + "cabi.toml": 'body = """\nstruct InternalError;\nuse crate::InternalError as BeforeError;\n"""',
                producer + "errors.toml": ('body = """\npub enum BeforeError { Closed }\npub enum AfterError { Busy }\n'
                                           'pub use crate::InternalError as AliasOnlyError;\n"""'),
                producer + "helpers.toml": 'body = """\nuse crate::InternalError as AfterError;\n"""',
                "kotlin-sdk/code-structures/kotlin/api.toml": ('body = """\nval a: BeforeException = TODO()\n'
                                                               'val b: AfterException = TODO()\n'
                                                               'val c: AliasOnlyException = TODO()\n"""'),
            }
            for rel, content in files.items():
                path = root / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            findings, stats = check_config._decl_scan(check_config.Context(root, stack_root=root))
            self.assertEqual([(f["target"], f["kind"], f["name"]) for f in findings],
                             [("kotlin-sdk", "K1", "AliasOnlyException")])
            for name in ("BeforeException", "AfterException"):
                self.assertTrue(any(key[:4] == ("kotlin-sdk", name, "kotlin", "template")
                                    and producer + "errors.toml:" in key[4] for key in stats["accepted"]))

    def test_public_callable_overloads_remain_visible_in_either_order(self):
        declarations = ("@Composable private fun Draw(x: Int) {}",
                        "@Composable public fun Draw() {}")
        for sdk in (declarations, declarations[::-1]):
            with self.subTest(sdk=sdk):
                findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",), sdk, "fun ui() { Draw() }")
                self.assertEqual(findings, [])

    def test_kotlin_annotations_preserve_private_visibility(self):
        declarations = (
            'private @Deprecated(message = "x", replaceWith = ReplaceWith("Y")) class Hidden(val x: Int)',
            'private @[Suppress("UNUSED")] class Hidden(val x: Int)',
            'private @Suppress("UNUSED")class Hidden(val x: Int)',
            'private @MyAnn<String> class Hidden(val x: Int)',
            'private @Deprecated(message = "x", replaceWith = ReplaceWith("Y")) fun Hidden(x: Int) {}',
            'private @[Composable Suppress("UNUSED")] fun Hidden(x: Int) {}',
            'private @Composable()fun Hidden(x: Int) {}',
            'private inner class Hidden(val x: Int)',
            'private @Suppress("UNUSED") inner class Hidden(val x: Int)',
            'private @`MyAnn` class Hidden(val x: Int)',
            'private @`MyAnn` fun Hidden(x: Int) {}',
            'private @pkg.`My Ann`<String>() fun Hidden(x: Int) {}',
            'private @receiver:MyAnn fun String.Hidden() {}',
            'private @ MyAnn fun Hidden() {}',
            'private @ MyAnn class Hidden',
            'private @ pkg . MyAnn class Hidden',
            'private @ [MyAnn] class Hidden',
            'private @ MyAnn class `Hidden`',
        )
        for declaration in declarations:
            with self.subTest(declaration=declaration):
                use = "val example = Hidden(1)"
                findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",),
                                                (declaration + "\n" + use,), use)
                self.assertEqual([(f["target"], f["kind"]) for f in findings if f["name"] == "Hidden"],
                                 [("android-app", "K1")])

    def test_kotlin_callable_with_nested_generic_bound(self):
        declaration = "public fun <T : List<String>> PublicGen(x: T) {}"
        use = "fun call(x: List<String>) { PublicGen(x) }"
        allow = '[language.kotlin.stdlib]\nreason = "Kotlin collections"\nnames = ["List"]\n'
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",), (declaration, use), use, allow)
        self.assertEqual(findings, [])

    def test_kotlin_extension_receivers_export_the_callable(self):
        for receiver in ('((Int) -> Unit)', '((Int) -> Unit)?', '<T> ((T) -> Unit)',
                         '@Suppress("UNUSED") String', '<T : List<String>> (@Suppress("UNUSED") T)',
                         '@`My Ann`<String>() String', '@[Suppress("UNUSED")] String', 'String',
                         '@MyAnn ("x") String', '@MyAnn <Int> String', '@MyAnn ((Int) -> Unit)',
                         '@ MyAnn String', '@ [MyAnn] String', '@pkg . MyAnn String',
                         '@receiver:MyAnn String', '@receiver : [MyAnn] String',
                         '`MyReceiver`', 'pkg.`MyReceiver`'):
            with self.subTest(receiver=receiver):
                findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",),
                                                (f'public fun {receiver}.PublicGen() {{}}',),
                                                'fun call() { PublicGen(); MissingGen() }')
                self.assertEqual([(f["kind"], f["name"]) for f in findings if f["target"] == "android-app"],
                                 [("K1", "MissingGen")])

    def test_kotlin_backticked_callable_name_resolves_only_as_a_callable(self):
        declarations = ("fun String.`PublicGen`() {}", "private fun String.`PrivateGen`() {}")
        use = "fun call() { PublicGen(); PrivateGen() }\nval value: PublicGen = TODO()"
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",), declarations, use)
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings if f["target"] == "android-app"],
                              [("K1", "PrivateGen"), ("K1", "PublicGen")])

    def test_kotlin_annotated_primary_constructor_checks_call_labels(self):
        for prefix in ('@Deprecated(message = "x", replaceWith = ReplaceWith("Y")) ',
                       '@[Suppress("UNUSED")] ', '@MyAnn<String> ', '@Suppress("UNUSED")',
                       '@`Some Ann`<List<String>>() internal ', '@MyAnn ("x") ', '@MyAnn<String> ("x") ',
                       '@MyAnn\n("x") ', '@MyAnn <String>("x") ', '@ MyAnn ',
                       '@ [MyAnn] ', '@pkg . MyAnn '):
            with self.subTest(prefix=prefix):
                findings, stats = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",),
                                                    (f'class MyBox {prefix}constructor(val value: Int)',),
                                                    'val a = MyBox(value = 1)\nval b = MyBox(bogusArg = 1)')
                app = [f for f in findings if f["target"] == "android-app"]
                self.assertEqual([(f["kind"], f["name"]) for f in app], [("K3", "bogusArg")])
                self.assertEqual(stats["k3_ctor_checked"], 1)

    def test_kotlin_backticked_types_keep_visibility_and_constructor_labels(self):
        sdk = """class `MyBox`(val value: Int)
private @ MyAnn class `Hidden`
interface `MyInterface`
object `MyObject`
typealias `MyAlias` = MyBox
private class `when`(val value: Int)
interface `lower interface`
object `companion object`
typealias `odd name` = MyBox"""
        declarations = {d.name: d for d in check_config._decl_parse(sdk, "kotlin")}
        self.assertEqual({name: (d.kind, d.exported) for name, d in declarations.items()}, {
            "MyBox": ("class", True), "Hidden": ("class", False),
            "MyInterface": ("interface", True), "MyObject": ("object", True), "MyAlias": ("typealias", True),
            "when": ("class", False), "lower interface": ("interface", True),
            "companion object": ("object", True), "odd name": ("typealias", True),
        })
        self.assertEqual(declarations["MyBox"].inits, [(["value"], {"value"})])
        self.assertEqual(declarations["when"].inits, [(["value"], {"value"})])
        self.assertEqual(declarations["odd name"].bases, {"MyBox"})
        for rhs in ("UnknownType", "`UnknownType`"):
            with self.subTest(rhs=rhs):
                self.assertEqual(check_config._decl_type_uses(f"typealias `AliasType` = {rhs}", "kotlin"),
                                 [("UnknownType", 0, "typealias")])
        findings, _ = self.scan_targets("kotlin", "kotlin-sdk", ("android-app",), (sdk,),
                                        "val a = MyBox(value = 1)\nval b = MyBox(wrong = 2)\nval h: Hidden = TODO()")
        self.assertCountEqual([(f["kind"], f["name"]) for f in findings if f["target"] == "android-app"],
                              [("K3", "wrong"), ("K1", "Hidden")])

    def test_kotlin_import_alias_is_local_and_real_casts_remain_visible(self):
        for statement in ("import a.b.Orig as LocalAlias", "import a.b.Orig\n as LocalAlias",
                          "import a.b.Orig as\n LocalAlias", "import a.b.`Orig` as `LocalAlias`",
                          "import a . b .\n`Orig`\n as\n `LocalAlias`"):
            with self.subTest(statement=statement):
                declarations = check_config._decl_parse(statement, "kotlin")
                self.assertEqual([(d.name, d.kind, d.exported) for d in declarations],
                                 [("LocalAlias", "typealias", False)])
                code = statement + "\nval x = other as LocalAlias\nval y = other is RealType"
                import_line = statement[:statement.index("Orig")].count("\n")
                cast_line = statement.count("\n") + 1
                self.assertCountEqual(check_config._decl_type_uses(code, "kotlin"),
                                      [("Orig", import_line, "import"), ("LocalAlias", cast_line, "cast"),
                                       ("RealType", cast_line + 1, "cast")])
        code = """import a.b.KnownType.member
import a.b.`OwnerType`.*
import a.OuterType.InnerType.member as memberAlias
import a.b.lowercase as LocalAlias
import a.b.CONSTANT"""
        self.assertCountEqual(check_config._decl_type_uses(code, "kotlin"),
                              [("KnownType", 0, "import"), ("OwnerType", 1, "import"), ("InnerType", 2, "import")])
        for path in ("a.b.MyBox", "a.b.`when`"):
            with self.subTest(path=path):
                declarations = check_config._decl_parse(f"import {path} as `odd name`", "kotlin")
                self.assertEqual([(d.name, d.kind, d.exported) for d in declarations],
                                 [("odd name", "typealias", False)])
        self.assertEqual(check_config._decl_parse("import a.b.lowercase as `odd name`", "kotlin"), [])

    def test_kotlin_import_members_and_same_line_aliases(self):
        code = ("import a.b.MyType.MY_CONST\nimport a.b.Orig as LocalAlias; import c.d.Other as SecondAlias\n"
                "import TopLevelType as TopAlias\nimport a.b.`OuterType`.InnerType.`OTHER_CONST`\n"
                "val v = other as SecondAlias")
        self.assertCountEqual([(d.name, d.exported) for d in check_config._decl_parse(code, "kotlin")],
                              [("LocalAlias", False), ("SecondAlias", False), ("TopAlias", False)])
        self.assertCountEqual(check_config._decl_type_uses(code, "kotlin"),
                              [("MyType", 0, "import"), ("Orig", 1, "import"), ("Other", 1, "import"),
                               ("TopLevelType", 2, "import"), ("InnerType", 3, "import"), ("SecondAlias", 4, "cast")])

    def test_kotlin_backticked_type_use_positions(self):
        code = ("val x: `MyType` = `MyType`(1)\nval y: List<`MyElement`> = `MyType`.create()\n"
                "val k = `MyType`::class\nclass Child : `MyBase`()\n"
                "class `DeclaredOnly`(val x: Int)\nval z = obj.`MemberCall`()")
        self.assertCountEqual(check_config._decl_type_uses(code, "kotlin"),
                              [("MyType", 0, "type"), ("MyType", 0, "ctor"), ("List", 1, "type"),
                               ("MyElement", 1, "generic"), ("MyType", 1, "receiver"), ("MyType", 2, "metatype"),
                               ("MyBase", 3, "type"), ("MyBase", 3, "ctor")])

    def test_example_notes_keep_only_fenced_code(self):
        content = '''[examples]
notes = """
The registry exposes its constants: `RegistryValues.SAMPLE` is generated.
"""
sample_file = """val x: `SampleType` = create()"""
[examples.more]
notes = """
A note about the sample: `IgnoredType`.
```kotlin
val f: `FencedType` = create()
```
"""
[examples.short]
notes = "A note about a call: `IgnoredType`.create()"
sample_file = "val s: `SingleLineType` = create()"
'''
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "examples.toml"
            path.write_text(content, encoding="utf-8")
            snippets = check_config._decl_snippets(path, path.name, "kotlin-app", ["kotlin"])
        uses = [(name, snippet.line + offset) for snippet in snippets if snippet.lang
                for name, offset, _ in check_config._decl_type_uses(snippet.text, snippet.lang)]
        self.assertCountEqual(uses, [("SampleType", 5), ("FencedType", 10), ("SingleLineType", 15)])

    def test_swift_attributes_and_modifiers_preserve_private_visibility(self):
        for declaration in ('private @available(iOS 17, *) struct Hidden { let x: Int }',
                            'fileprivate @objc(HiddenObj) class Hidden {}',
                            'private distributed actor Hidden {}', 'private nonisolated class Hidden {}'):
            with self.subTest(declaration=declaration):
                use = "func read(_ x: Hidden) {}"
                findings, _ = self.scan_targets("swift", "swift-sdk", ("swift-app",), (declaration, use), use)
                self.assertEqual([(f["target"], f["kind"]) for f in findings if f["name"] == "Hidden"],
                                 [("swift-app", "K1")])


class BoundaryLexerTests(unittest.TestCase):
    def assert_boundary_cases(self, path, cases, diagnostic=None):
        stack = Path(check_config.__file__).resolve().parent.parent
        with tempfile.TemporaryDirectory() as tmp:
            fixture = Path(tmp) / path
            fixture.parent.mkdir(parents=True)
            fixture.touch()
            subprocess.run(["git", "init", "-q"], cwd=tmp, check=True)
            subprocess.run(["git", "add", path], cwd=tmp, check=True)
            for code in cases:
                with self.subTest(path=path, code=code):
                    fixture.write_text(code + "\n", encoding="utf-8")
                    result = subprocess.run(
                        ["bash", stack / "repo-scripts/check_boundaries.sh"], cwd=tmp,
                        env={**os.environ, "HACHI_STACK_ROOT": str(stack)}, capture_output=True, text=True,
                    )
                    self.assertEqual(result.stderr, "")
                    self.assertEqual(result.returncode, int(diagnostic is not None), result.stdout)
                    if diagnostic is None:
                        self.assertEqual(result.stdout.strip(), "check-boundaries: OK")
                    else:
                        self.assertIn(diagnostic, result.stdout)
                        self.assertIn("check-boundaries: 1 violation(s)", result.stdout)

    def test_import_and_alias_slash_contexts(self):
        for path, statement, diagnostic in (
            ("web/apps/portal/src/a.ts", 'import { Secret } from "../../../../backend/src"',
             "import specifier '../../../../backend/src'"),
            ("web/apps/portal/vite.config.ts",
             'export default { resolve: { alias: { "@evil": "../../../backend/src" } } }',
             "Vite alias '../../../backend/src'"),
        ):
            prefixes = lexer_cases("import-prefix", "js-import-prefix")
            self.assert_boundary_cases(path, (after_prefix(p, statement) for p in prefixes), diagnostic)
        self.assert_boundary_cases("web/apps/portal/src/a.js", lexer_cases("js-local", "js-ts-local"))
        self.assert_boundary_cases("web/apps/portal/src/a.ts", lexer_cases("ts-local", "js-ts-local"))
        self.assert_boundary_cases("web/apps/portal/src/a.ts", lexer_cases("ts-source"),
                                   "import specifier '../../../../backend/src'")

    def test_check_19_and_boundary_lexers_agree(self):
        for source in PARITY_IMPORTS:
            with self.subTest(source=source):
                code = source.replace(IMPORT_CALL, "1 as UndeclaredBogusType")
                line = code[:code.index("UndeclaredBogusType")].count("\n")
                self.assertIn(("UndeclaredBogusType", line, "cast"), check_config._decl_type_uses(code, "typescript"))
        for source in PARITY_REGEXES:
            with self.subTest(source=source):
                code = source.replace(REGEX_IMPORT, "FakeRegexType.size()")
                uses = check_config._decl_type_uses(code, "typescript")
                self.assertNotIn("FakeRegexType", [name for name, _, _ in uses])
        self.assert_boundary_cases("web/apps/portal/src/a.ts", PARITY_IMPORTS,
                                   "import specifier '../../../../backend/src'")
        self.assert_boundary_cases("web/apps/portal/src/a.ts", PARITY_REGEXES)
        # A type alias named as type-checks, and its use keeps the alias argument at run time.
        alias = ('type as = string;\nexport default { resolve: { alias: '
                 'buildAliases<Record<as, string>>({ "@evil": "../../../backend/src" }) } };')
        self.assert_boundary_cases("web/apps/portal/vite.config.ts", (alias,), "Vite alias '../../../backend/src'")

    def test_asserts_predicate_continues_after_a_line_break(self):
        # tsc reads is on the line after asserts and its subject as the predicate operator. esbuild
        # and SWC reject that form, so it stays out of the shared lexer cases.
        source = f"const r = makeFn<{{ f(x): asserts x\n is T }}> / 2; {IMPORT_CALL}; const z = 1 / 2;"
        code = source.replace(IMPORT_CALL, "1 as UndeclaredBogusType")
        self.assertIn(("UndeclaredBogusType", 1, "cast"), check_config._decl_type_uses(code, "typescript"))
        self.assert_boundary_cases("web/apps/portal/src/a.ts", (source,), "import specifier '../../../../backend/src'")

    def test_javascript_function_and_class_expression_division(self):
        statement = 'import { Secret } from "../../../../backend/src"'
        self.assert_boundary_cases("web/apps/portal/src/a.js",
                                   (after_prefix(p, statement) for p in lexer_cases("js-import-prefix")),
                                   "import specifier '../../../../backend/src'")

    def test_vite_assertions_and_runtime_comparisons(self):
        self.assert_boundary_cases("web/apps/portal/vite.config.ts", lexer_cases("vite-source"),
                                   "Vite alias '../../../backend/src'")
        for group, diagnostic in (("vite", "Vite alias '../../../backend/src'"), ("vite-local", None)):
            cases = (f'export default {{ resolve: {{ alias: {expr}, customRoot: "../../../outside" }} }};'
                     for expr in lexer_cases(group))
            self.assert_boundary_cases("web/apps/portal/vite.config.ts", cases, diagnostic)
        cases = (f"export default {{ resolve: {{ alias: {expr} }} }};" for expr in lexer_cases("vite-type-import"))
        self.assert_boundary_cases("web/apps/portal/vite.config.ts", cases, "import specifier '../../../backend/src'")

    def test_gradle_grouped_branch_and_infix_receivers(self):
        for group, diagnostic in (("gradle", ":sdk:testing is a test-only sdk project"), ("gradle-local", None)):
            cases = (f"dependencies {{ testImplementation({expr}) }}" for expr in lexer_cases(group))
            self.assert_boundary_cases("android/sdk/agent/domain/build.gradle.kts", cases, diagnostic)

    def test_imports_and_aliases_after_statement_boundaries(self):
        division = '\nconst ratio = total\n  / 2; const sep = "/"; '
        prefixes = [decl + division for decl in OBJECT_SIGNATURES]
        prefixes.extend(code + "\n" for code in statement_regex_cases('/`/.test("x")'))
        self.assert_boundary_cases("web/apps/portal/src/a.ts",
                                   (p + 'import { Secret } from "../../../../backend/src"' for p in prefixes),
                                   "import specifier '../../../../backend/src'")
        alias = 'export default { resolve: { alias: { "@evil": "../../../backend/src" } } }'
        self.assert_boundary_cases("web/apps/portal/vite.config.ts",
                                   (OBJECT_SIGNATURES[0] + division + alias,
                                    'type Handler = () => void\ntype Alias = number\n/`/.test("x")\n' + alias),
                                   "Vite alias '../../../backend/src'")

    def test_vite_generic_calls_and_comparisons(self):
        target = '{ "@evil": "../../../backend/src" }'
        expressions = [f"{callee}<string, string>({target})" for callee in
                       ("getBuilder()", "builders[0]", "buildAliases!", "buildAliases?.", "(buildAliases)")]
        expressions.extend((
            f"buildAliases<-1, string>({target})", f"buildAliases<<T = string>(x: T) => T, string>({target})",
            f"isProd ? {{}} as Record<string, -1> : {target}",
            f"a < [buildAliases({target})].length | b > (0) ? {{}} : {{}}",
            f'a < {target}["@evil"].length & b > (0) ? {{}} : {{}}',
            'a < [{ find: "@evil", replacement: "../../../backend/src" }].length * 1 > (0) ? {} : {}',
        ))
        self.assert_boundary_cases("web/apps/portal/vite.config.ts",
                                   (f"export default {{ resolve: {{ alias: {expr} }} }};" for expr in expressions),
                                   "Vite alias '../../../backend/src'")
        self.assert_boundary_cases("web/apps/portal/vite.config.ts", (
            'export default { alias: getBuilder()<"../../../backend/src", -1>({}) }',
            'export default { alias: a < [buildAliases({ x: "./local" })].length * 2 > (0), other: "../../../outside" }',
        ))

    def test_gradle_nonnull_and_grouped_configuration_calls(self):
        project = '(project(":sdk:testing-android"))'
        expressions = [receiver + project for receiver in (
            "implementation!!", '"implementation"!!', '\n  "implementation"!!\n    ',
            '("implementation"!!).invoke', '("implementation"!!)', '(("implementation")!!).invoke',
            '"implementation"!!!!.invoke',
        )]
        expressions.extend((
            f'if (true) ("implementation"){project} else project(":sdk:runtime")',
            f'if (false) project(":sdk:runtime") else ("implementation"){project}',
            f'if (true) (implementation).invoke{project} else project(":sdk:runtime")',
        ))
        self.assert_boundary_cases("android/app/build.gradle.kts",
                                   (f"dependencies {{ testImplementation({expr}) }}" for expr in expressions),
                                   ":sdk:testing-android is a test-only sdk project")
        self.assert_boundary_cases("android/app/build.gradle.kts", (
            f'dependencies {{ testImplementation({factory}("implementation"!!)!!{project}) }}'
            for factory in ("factory", "getFactory()", "factory!!")
        ))


class RepositoryScriptTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)

    def check_script(self, name, expected, *args, stage=True):
        stack = Path(check_config.__file__).resolve().parent.parent
        if stage:
            subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        result = subprocess.run(["bash", stack / "repo-scripts" / name, *args], cwd=self.root,
                                env={**os.environ, "HACHI_STACK_ROOT": str(stack)}, text=True,
                                errors="replace", capture_output=True)
        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
        self.stderr = result.stderr
        return result.stdout.splitlines()

    def write_files(self, files):
        for name, source in files.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")

    def test_wear_screenshot_fakes_stay_in_the_test_source_set(self):
        template = scripts_dir.parent / "wear-app/code-structures/kotlin/composition_root/_template/module_build_script.toml"
        body = tomllib.loads(template.read_text(encoding="utf-8"))["template"]["body"]
        path = "android/wear/app/build.gradle.kts"
        edge = 'screenshotTestImplementation(project(":sdk:testing-android"))'
        self.assertIn(edge, body)
        self.write_files({path: body})
        self.check_script("check_boundaries.sh", 0)
        for config in ("implementation", "debugImplementation", "screenshotImplementation"):
            with self.subTest(config=config):
                self.write_files({path: body.replace(edge, config + '(project(":sdk:testing-android"))')})
                output = "\n".join(self.check_script("check_boundaries.sh", 1))
                self.assertIn(":sdk:testing-android is a test-only sdk project", output)
        self.write_files({path: body.replace(edge, edge.replace("testing-android", "testing"))})
        output = "\n".join(self.check_script("check_boundaries.sh", 1))
        self.assertIn(":sdk:testing is a test-only sdk project", output)

    def test_rust_and_typescript_layer_edges_agree(self):
        layers = ("domain", "application", "infrastructure", "presentation")
        allowed = {("application", "domain"), ("infrastructure", "domain"),
                   ("infrastructure", "application"), ("presentation", "application")}
        rust = ("backend", "sdk", "contracts", "desktop", "graphics", "runtime", "wasm")
        typescript = (("ts-sdk/src/modules/orders", "api"), ("wasm/worker/src", "presentation"))
        for source, target in permutations(layers, 2):
            with self.subTest(source=source, target=target):
                # Rewrite every layer so only the edge under test is present.
                files, origins = {}, set()
                for workspace in rust:
                    for layer in layers:
                        path = f"{workspace}/crates/orders/{layer}/Cargo.toml"
                        files[path] = f'[package]\nname = "orders-{layer}"\nversion = "1.0.0"\n'
                        if layer == source:
                            origins.add(path)
                            files[path] += f'[dependencies]\norders-{target} = {{ path = "../{target}" }}\n'
                for root, facade in typescript:
                    destination = facade if target == "presentation" else target
                    for layer in layers:
                        folder = facade if layer == "presentation" else layer
                        path = f"{root}/{folder}/sample.ts"
                        files[f"{root}/{folder}/index.ts"] = 'export * from "./sample.js";\n'
                        files[path] = "export const value = 1;\n"
                        if layer == source:
                            origins.add(path)
                            files[path] = f'export {{ value }} from\n  "../{destination}/index.js";\n'
                self.write_files(files)
                legal = (source, target) in allowed
                output = self.check_script("check_boundaries.sh", 0 if legal else 1)
                violations = {line.split(":")[1].strip() for line in output
                              if line.startswith("VIOLATION:") and "layer edge" in line}
                self.assertEqual(violations, set() if legal else origins, output)

    def test_typescript_sdk_kernel_and_same_layer_imports(self):
        root = "ts-sdk/src"
        api = f"{root}/modules/books/api/surfaces/api.ts"
        app = f"{root}/modules/books/application/orchestration/use_case.ts"
        kernel = f"{root}/kernel/kernel_types.ts"
        direct = 'import type { SdkLoanId } from "../../../../kernel/kernel_types.js";\n'
        legal = {
            kernel: "export type SdkLoanId = string;\n",
            api: direct + 'export * from "../errors/index.js";\n'
                          'export * from "../../../../shared/common/api/errors/index.js";\n',
            app: direct + 'export * from "../dtos/index.js";\n'
                          'export * from "../../../../shared/core/application/errors/index.js";\n',
            f"{root}/modules/books/domain/models/book.ts": direct,
            f"{root}/modules/books/infrastructure/adapters/adapter.ts": direct,
        }
        self.write_files(legal)
        self.check_script("check_boundaries.sh", 0)
        forbidden = {
            api: ("../../../loans/api/surfaces/index.js", "../../../../shared/core/api/errors/index.js"),
            app: ("../../../loans/application/dtos/index.js", "../../../../shared/common/application/errors/index.js"),
            kernel: ("../modules/books/domain/models/index.js", "../shared/common/api/errors/index.js",
                     "../composition/index.js"),
        }
        self.write_files({path: "".join(f'export * from "{spec}";\n' for spec in specs)
                          for path, specs in forbidden.items()})
        output = self.check_script("check_boundaries.sh", 1)
        for path, specs in forbidden.items():
            for spec in specs:
                self.assertTrue(any(path in line and spec in line and "layer edge" in line
                                    for line in output), (path, spec, output))

    def test_apps_use_only_their_permitted_packages(self):
        for app, package in (("staff-console", "audio"), ("desktop", "wasm-redactor")):
            self.write_files({
                f"web/apps/{app}/package.json": '{"dependencies":{"@demo/' + package + '":"workspace:*"}}',
                f"web/packages/{package}/package.json": '{"name":"@demo/' + package + '"}',
            })
            self.assertIn(f"{app} -> {package}", "\n".join(self.check_script("check_boundaries.sh", 1)))

    def test_web_package_graph_rejects_cycles(self):
        self.write_files({
            "web/packages/ui/package.json": '{"name":"ui","dependencies":{"i18n":"workspace:*"}}',
            "web/packages/i18n/package.json": '{"name":"i18n","dependencies":{"ui":"workspace:*"}}',
        })
        self.assertIn("i18n -> ui", "\n".join(self.check_script("check_boundaries.sh", 1)))
        self.write_files({"web/packages/i18n/package.json": '{"name":"i18n"}'})
        self.check_script("check_boundaries.sh", 0)

    def test_web_manifest_requires_exact_external_and_workspace_internal_pins(self):
        path = "web/apps/web/package.json"
        self.write_files({"web/packages/ui/package.json": '{"name":"ui"}',
                          path: '{"dependencies":{"ui":"1.0.0","react":"^19.0.0"}}'})
        output = "\n".join(self.check_script("check_boundaries.sh", 1))
        self.assertIn("must use workspace:*", output)
        self.assertIn("exact version pin", output)
        self.write_files({path: '{"dependencies":{"ui":"workspace:*","react":"19.0.0"}}'})
        self.check_script("check_boundaries.sh", 0)

    def test_rust_contract_crates_follow_the_declared_workspace_edges(self):
        rules = scripts_dir.parent / "_cross_target/design-rules/organization/contracts-workspace.toml"
        entries = tomllib.loads(rules.read_text(encoding="utf-8"))["crates"].values()
        crates = [entry for entry in entries if entry["package"] != "xtask"]
        files, forbidden = {}, set()
        for source in crates:
            path = source["path"] + "Cargo.toml"
            lines = ['[package]', f'name = "{source["package"]}"', '[dependencies]']
            for target in crates:
                if target == source:
                    continue
                relative = os.path.relpath(target["path"], source["path"])
                lines.append(f'{target["package"]} = {{ path = "{relative}" }}')
                if target["package"] not in source["allowed_workspace_crates"]:
                    forbidden.add(f"{path}:{len(lines)}")
            files[path] = "\n".join(lines) + "\n"
        self.write_files(files)
        output = self.check_script("check_boundaries.sh", 1)
        actual = {line.split(": ")[1] for line in output if line.startswith("VIOLATION:")}
        self.assertEqual(actual, forbidden)

    def test_rust_contract_owners_cover_renames_and_workspace_inheritance(self):
        kernel = "contracts/crates/shared/kernel/domain/Cargo.toml"
        cabi = "sdk/crates/shared/cabi/presentation/Cargo.toml"
        surface = "sdk/crates/books/presentation/Cargo.toml"
        self.write_files({
            "contracts/Cargo.toml": '[workspace.dependencies]\nwire = { package = "shared-api-domain", path = "crates/shared/api/domain" }\n',
            kernel: '[dependencies]\nthiserror = "2"\n',
            "contracts/crates/shared/serialization/presentation/Cargo.toml": '[dependencies]\nserde = "1"\n',
            "sdk/Cargo.toml": '[workspace.dependencies]\njson = { package = "shared-serialization-presentation", path = "../contracts/crates/shared/serialization/presentation" }\n',
            cabi: '[dependencies]\njson.workspace = true\n',
            surface: '[dependencies]\nshared-api-application.workspace = true\n',
        })
        self.check_script("check_boundaries.sh", 0)
        self.write_files({
            kernel: '[dependencies]\nwire.workspace = true\n',
            surface: '[dependencies]\njson.workspace = true\n',
            "sdk/crates/orders/presentation/Cargo.toml":
                '[dependencies]\ncodec = { package = "shared_serialization_presentation", version = "1" }\n',
            "contracts/crates/shared/serialization/infrastructure/Cargo.toml":
                '[build-dependencies]\nbase = { package = "shared-kernel-domain", version = "1" }\n',
        })
        output = self.check_script("check_boundaries.sh", 1)
        sites = [line.split(": ")[1] for line in output if line.startswith("VIOLATION:")]
        self.assertCountEqual(sites, [f"{kernel}:2", f"{surface}:2",
                                     "sdk/crates/orders/presentation/Cargo.toml:2",
                                     "contracts/crates/shared/serialization/infrastructure/Cargo.toml:2"])

    def test_rust_kernel_owner_and_extra_module_segments(self):
        files = {
            "sdk/crates/shared/kernel/domain/Cargo.toml": '[package]\nname = "shared-kernel-domain"\n',
            "backend/crates/shared/kernel/domain/src/lib.rs": "pub mod ids;\n",
            "sdk/crates/orders/nested/domain/Cargo.toml": '[package]\nname = "nested-domain"\n',
            "runtime/crates/shared/clock/extra/application/Cargo.toml": '[package]\nname = "extra-application"\n',
        }
        self.write_files(files)
        output = self.check_script("check_boundaries.sh", 1)
        paths = [line.split(": ")[1] for line in output if line.startswith("VIOLATION:")]
        self.assertCountEqual(paths, list(files))

    def test_rust_deep_shared_and_macro_owner_layouts(self):
        def manifest(package, library):
            return f'[package]\nname = "{package}"\n[lib]\nname = "{library}"\n'

        files = {}
        for workspace in ("backend", "sdk", "runtime", "graphics", "wasm", "desktop", "contracts"):
            module = "api" if workspace == "contracts" else "clock"
            files[f"{workspace}/crates/shared/{module}/domain/Cargo.toml"] = manifest(
                f"shared-{module}-domain", f"shared_{module}_domain")
        for layer in ("domain", "application", "infrastructure", "presentation"):
            files[f"backend/crates/shared/identity/auth_flow/{layer}/Cargo.toml"] = manifest(
                f"shared-identity-auth-flow-{layer}", f"shared_identity_auth_flow_{layer}")
        for workspace in ("backend", "sdk"):
            files[f"{workspace}/crates/shared/codec/macros/infrastructure/Cargo.toml"] = (
                manifest("shared-codec-macros-infrastructure", "shared_codec_macros_infrastructure")
                + "proc-macro = true\n")
        self.write_files(files)
        self.check_script("check_boundaries.sh", 0)

        invalid = {
            "backend/crates/shared/identity/session/token/domain/Cargo.toml":
                manifest("shared-identity-session-token-domain", "shared_identity_session_token_domain"),
            "backend/crates/identity/tokens/domain/Cargo.toml":
                manifest("identity-tokens-domain", "identity_tokens_domain"),
            "backend/crates/shared/identity/domain/application/Cargo.toml":
                manifest("shared-identity-domain-application", "shared_identity_domain_application"),
            "backend/crates/shared/identity/BadName/domain/Cargo.toml":
                manifest("shared-identity-bad-name-domain", "shared_identity_bad_name_domain"),
            "backend/crates/shared/identity/tokens/domain/Cargo.toml":
                manifest("shared-identity-domain", "shared_identity_tokens_domain"),
            "sdk/crates/shared/codec/macros/infrastructure/Cargo.toml":
                manifest("shared-codec-macros-infrastructure", "shared_codec_infrastructure"),
            "backend/crates/shared/identity/auth_flow/domain/Cargo.toml":
                files["backend/crates/shared/identity/auth_flow/domain/Cargo.toml"]
                + '[dependencies]\nshared-identity-auth-flow-application = { path = "../application" }\n',
        }
        for workspace in ("sdk", "runtime", "graphics", "wasm", "desktop", "contracts"):
            invalid[f"{workspace}/crates/shared/identity/tokens/domain/Cargo.toml"] = manifest(
                "shared-identity-tokens-domain", "shared_identity_tokens_domain")
        self.write_files(invalid)
        output = self.check_script("check_boundaries.sh", 1)
        paths = [line.split(": ")[1].split(":")[0] for line in output if line.startswith("VIOLATION:")]
        self.assertCountEqual(paths, list(invalid))

    def test_desktop_direct_sdk_path_requires_cabi(self):
        path = "desktop/crates/shell/infrastructure/Cargo.toml"
        self.write_files({path: '[dependencies]\ncore = {path = "../../../../sdk", features = ["other"]}'})
        self.assertIn("cabi", "\n".join(self.check_script("check_boundaries.sh", 1)))
        self.write_files({path: '[dependencies.core]\npath = "../../../../sdk"\nfeatures = [\n"other", "cabi",\n]'})
        self.check_script("check_boundaries.sh", 0)

    def test_desktop_inherited_sdk_path_combines_features(self):
        root = "desktop/Cargo.toml"
        path = "desktop/crates/shell/infrastructure/Cargo.toml"
        self.write_files({root: '[workspace.dependencies]\ncore = {path = "../sdk"}',
                          path: '[dependencies]\ncore.workspace = true'})
        self.assertIn("cabi", "\n".join(self.check_script("check_boundaries.sh", 1)))
        self.write_files({path: '[dependencies]\ncore = {workspace = true, features = ["cabi"]}'})
        self.check_script("check_boundaries.sh", 0)
        self.write_files({root: '[workspace.dependencies]\ncore = {path = "../sdk", features = ["cabi"]}',
                          path: '[dependencies]\ncore.workspace = true'})
        self.check_script("check_boundaries.sh", 0)

    def test_sdk_export_name_as_function_is_not_an_attribute(self):
        self.write_files({"sdk/src/lib.rs": 'fn export_name() {}\ntype Callback = extern "C" fn();'})
        self.check_script("check_boundaries.sh", 0)

    def test_swift_package_local_sdk_prefix(self):
        path = "ios/swift-sdk/Package.swift"
        self.write_files({path: 'let folder = "../sdk-baselines"'})
        self.assertIn("requires a tracked Swift SDK graph checker",
                      "\n".join(self.check_script("check_boundaries.sh", 1)))
        self.write_files({"ios/swift-sdk/Scripts/check_boundaries.py": "raise SystemExit(0)\n"})
        self.check_script("check_boundaries.sh", 0)
        self.write_files({path: 'let folder = "../sdk/crates"'})
        self.assertIn("reaches another workspace",
                      "\n".join(self.check_script("check_boundaries.sh", 1)))

    def test_swiftpm_paths_obey_apple_source_edges(self):
        ios = "ios/swift-app/Package.swift"
        mac = "macos/macos-app/Package.swift"
        watch = "ios/watchos-app/Package.swift"
        sdk = "ios/swift-sdk/Package.swift"
        valid = {
            ios: '.package(path: "../swift-sdk")\n',
            mac: '.package(name: "BooksSdk", path: "../../ios/swift-sdk")\n',
            watch: '.package(path: "Vendor/../cpp-sdk")\n/* .package(path: "../../c") */\n',
            sdk: '.package(path: "Vendor/c-sdk")\n// .package(path: "../../cpp-runtime")\n',
            "ios/swift-sdk/Scripts/check_boundaries.py": "raise SystemExit(0)\n",
        }
        self.write_files(valid)
        self.check_script("check_boundaries.sh", 0)
        self.write_files({
            ios: '.package(path: "../../macos/macos-app")\n.package(path: "../../cpp-runtime")\n',
            mac: '.package(name: "Remote", path: "../../c-backend")\n',
            watch: '.package(path: "../../c")\n.package(path:\n  "../../cpp-sdk")\n',
            sdk: '.package(path: "../../goose-runtime")\n.package(path: "../../sdk")\n',
        })
        output = self.check_script("check_boundaries.sh", 1)
        sites = [line.split(": ")[1] for line in output if "reaches another workspace" in line]
        self.assertCountEqual(sites, [f"{ios}:1", f"{ios}:2", f"{mac}:1", f"{watch}:1",
                                     f"{watch}:3", f"{sdk}:1", f"{sdk}:2"])

    def test_module_declarations_across_physical_lines(self):
        self.write_files({"sdk/src/mod.rs": "pub mod\nchild;\npub (crate) mod one;\n",
                          "pkg/__init__.py": "from . import a; from . import b\rfrom .import first\r"})
        self.check_script("check_module_files.sh", 0)
        self.write_files({"pkg/__init__.py": "import os\rprint(1)\r"})
        self.assertIn("pkg/__init__.py:2: print(1)", self.check_script("check_module_files.sh", 1))

    def test_uniffi_banner_in_a_literal_is_handwritten(self):
        self.write_project_identity()
        banner = 'val note = "// This file was autogenerated by some hot garbage in the \u0060uniffi\u0060 crate. Acme"'
        path = "android/sdk/shared/ffi/infrastructure/src/main/kotlin/Bindings.kt"
        self.write_files({path: banner + "\nclass First\nclass Second\n"})
        self.assertIn(path, self.check_script("check_module_files.sh", 1)[0])
        self.assertIn(path, self.check_script("rename.sh", 1, "--check")[0])

    def test_display_prefix_inside_derived_identifiers(self):
        self.write_files({".code-generation-config/config/project.toml":
                          'name="acmeapp"\ndisplay_name="Acme"\nenv_prefix="ACMEAPP"\nc_prefix="acmeapp"\n',
                          "docs/names.md": "acmeapp-core\nACMEAPP_API_KEY\nAcmeappCore\n"})
        self.check_script("rename.sh", 0, "--check")
        self.write_files({"docs/names.md": "acmeapp-core Acme"})
        self.check_script("rename.sh", 1, "--check")

    def test_masking_a_window_label_does_not_join_identifiers(self):
        self.write_project_identity("Acme Reader")
        self.write_files({"desktop/src/window.rs": 'acme.title("Acme Reader").desktop()'})
        self.check_script("rename.sh", 1, "--check")

    def test_base_url_contains_a_derived_identifier(self):
        self.write_project_identity()
        with (self.root / ".code-generation-config/config/project.toml").open("a", encoding="utf-8") as config:
            config.write('base_url_production = "https://acme-core.example.org"\n')
        self.write_files({"docs/connect.md": "Connect to https://acme-core.example.org"})
        self.check_script("rename.sh", 1, "--check")

    def test_appx_display_and_derived_attributes_on_one_line(self):
        self.write_project_identity("Acme Reader")
        path = "desktop/AppxManifest.xml"
        self.write_files({path: '<Task TaskId="acme-desktop-startup" DisplayName="Acme Reader"/>'})
        self.check_script("rename.sh", 0, "--check")
        self.write_files({path: '<Task TaskId="acme" DisplayName="Acme Reader"/>'})
        self.check_script("rename.sh", 1, "--check")

    def test_sdk_barrels_check_every_statement(self):
        for name in ("ts-sdk/src/index.ts", "wasm/worker/src/domain/index.ts"):
            with self.subTest(name=name):
                valid = ("/* exports only */ export type {\n  Item,\n} from\n  './models'; "
                         "export * from './with;semicolon';\nexport * as views from './views'\n")
                self.write_files({name: valid})
                self.check_script("check_module_files.sh", 0)
                for bad in ("export * from './surface'; export const bad = 1;",
                            "export {\n  Name\n} from './surface'; const bad = 1;"):
                    self.write_files({name: bad})
                    violations = self.check_script("check_module_files.sh", 1)
                    self.assertEqual(len(violations), 1)
                    self.assertIn("barrel index.ts", violations[0])
                    self.assertIn("bad", violations[0])
                self.write_files({name: valid})

    def test_only_named_rust_capability_facades_are_exempt(self):
        code = "pub fn helper() {}\n"
        self.write_files({"sdk/crates/shared/http/infrastructure/src/lib.rs": code})
        self.check_script("check_module_files.sh", 0)
        gateway = "sdk/crates/shared/gateway/infrastructure/src/lib.rs"
        self.write_files({gateway: code})
        self.assertIn(gateway, self.check_script("check_module_files.sh", 1)[0])

    def test_rust_module_attribute_after_semicolon(self):
        self.write_files({"sdk/src/mod.rs": "mod x; #[cfg(test)] mod tests;"})
        self.check_script("check_module_files.sh", 0)

    def test_derived_prefix_does_not_hide_a_full_display_name(self):
        self.write_project_identity("AcmeCore Reader")
        self.write_files({"docs/notes.md": "AcmeCore Reader"})
        self.check_script("rename.sh", 1, "--check")
        self.write_project_identity("AcmeCore")
        self.check_script("rename.sh", 0, "--check")

    def test_window_title_and_derived_identifier_can_share_a_line(self):
        self.write_project_identity("Acme Reader")
        path = "desktop/src/window.rs"
        title = 'AcmeCore::new().title("Acme Reader")'
        self.write_files({path: title})
        self.check_script("rename.sh", 0, "--check")
        self.write_files({path: title + " // Acme"})
        self.check_script("rename.sh", 1, "--check")

    def test_feature_registration_and_runtime_exposure_are_both_required(self):
        settings = "android/settings.gradle.kts"
        runtime = "android/sdk/runtime/build.gradle.kts"
        self.write_files({
            settings: 'if (enabled) { include(":sdk:agent:api") }',
            runtime: 'dependencies { api(project(path = (":sdk:agent:api"), configuration = variant)) }',
            "android/app/build.gradle.kts": 'dependencies { implementation(project((":sdk:agent:api"))) }',
        })
        self.check_script("check_boundaries.sh", 0)
        self.write_files({runtime: 'dependencies { implementation(project(":sdk:agent:api")) }'})
        self.assertIn("not a public sdk project", "\n".join(self.check_script("check_boundaries.sh", 1)))
        self.write_files({settings: 'if (true) { include(":sdk:shared:ffi") }'})
        self.assertIn("lacks a valid DDD layer suffix", "\n".join(self.check_script("check_boundaries.sh", 1)))

    def test_settings_include_arguments_and_matching_receiver(self):
        settings = "android/settings.gradle.kts"
        for call in ('include((":sdk:shared:ffi"))', 'this.include(":sdk:shared:ffi")',
                     'include(listOf(":sdk:kernel", ":sdk:shared:ffi"))'):
            with self.subTest(call=call):
                self.write_files({settings: call})
                self.assertIn("project :sdk:shared:ffi lacks a valid DDD layer suffix",
                              "\n".join(self.check_script("check_boundaries.sh", 1)))
        self.write_files({settings: 'fileTree("sources").matching { include(":sdk:shared:ffi") }'})
        self.check_script("check_boundaries.sh", 0)

    def test_sdk_test_fakes_and_fixture_are_not_exported(self):
        private_edges = {
            "android/sdk/books/domain/build.gradle.kts": 'testImplementation(project(":sdk:testing"))',
            "android/sdk/books/api/build.gradle.kts": 'androidTestImplementation(project(":sdk:testing-android"))',
            "android/sdk/runtime/build.gradle.kts": 'testImplementation(project(":sdk:testing-android"))',
            "android/sdk/fixture/build.gradle.kts": 'implementation(project(":sdk:runtime"))',
        }
        self.write_files(private_edges)
        self.check_script("check_boundaries.sh", 0)
        self.write_files({path: line.replace("Implementation", "Api").replace("implementation", "api")
                          for path, line in private_edges.items()})
        output = self.check_script("check_boundaries.sh", 1)
        violations = [line.split(": ")[1] for line in output if line.startswith("VIOLATION:")]
        self.assertCountEqual(violations, [f"{path}:1" for path in private_edges])

    def test_runtime_constraints_and_implementation_do_not_export_projects(self):
        projects = (":sdk:agent:api", ":sdk:kernel", ":sdk:shared:common:api")
        self.write_files({
            "android/settings.gradle.kts": 'include(listOf(":sdk:agent:api", ":sdk:device:api"))',
            "android/sdk/runtime/build.gradle.kts": """dependencies {
    constraints { api(project(":sdk:agent:api")) }
    constraints {
        api(project(":sdk:kernel")) { because("}") }
    }
    implementation(project(":sdk:kernel"))
    implementation(project(":sdk:shared:common:api"))
    api(project(":sdk:device:api"))
}""",
            "android/app/build.gradle.kts": "\n".join(
                f'implementation(project("{p}"))' for p in (*projects, ":sdk:device:api")),
        })
        lines = self.check_script("check_boundaries.sh", 1)
        self.assertEqual(sum(line.startswith("VIOLATION:") for line in lines), len(projects), lines)
        for project in projects:
            self.assertIn(project + " is not a public sdk project", "\n".join(lines))

    def test_feature_infrastructure_rejects_unlisted_shared_dependencies(self):
        for project in ("common:infrastructure", "core:application"):
            with self.subTest(project=project):
                self.write_files({
                    "android/sdk/agent/infrastructure/build.gradle.kts":
                        'dependencies { implementation(project(":sdk:shared:' + project + '")) }',
                })
                lines = self.check_script("check_boundaries.sh", 1)
                self.assertIn(f"may not depend on :sdk:shared:{project}", "\n".join(lines))

    def test_boundaries_fail_on_an_unreadable_tracked_source(self):
        if os.geteuid() == 0:
            self.skipTest("root reads a file with mode 000")
        for name in ("sdk/src/lib.rs", "android/app/build.gradle.kts", "web/apps/portal/src/index.ts"):
            with self.subTest(name=name):
                self.write_files({name: ""})
                source = self.root / name
                subprocess.run(["git", "add", "."], cwd=self.root, check=True)
                source.chmod(0)
                try:
                    lines = self.check_script("check_boundaries.sh", 2, stage=False)
                finally:
                    source.chmod(0o644)
                self.assertNotIn("check-boundaries: OK", lines)
                self.assertIn(name, self.stderr)

    def test_gates_refuse_linked_files_and_replaced_parents(self):
        self.write_files({
            ".code-generation-config/config/project.toml":
                'name = "orbit"\ndisplay_name = "Orbit"\nenv_prefix = "ORBIT"\nc_prefix = "orbit"\n',
        })
        with tempfile.TemporaryDirectory() as tmp:
            outside = Path(tmp)
            for script, relative, args in (
                ("check_boundaries.sh", "web/apps/demo/package.json", ()),
                ("check_module_files.sh", "sdk/src/mod.rs", ()),
                ("rename.sh", "docs/notes.md", ("--check",)),
            ):
                path = self.root / relative
                target = outside / path.name
                target.write_text('{"dependencies":{"orbit-secret":"file:../other"}}', encoding="utf-8")
                path.parent.mkdir(parents=True)
                for parent in (False, True):
                    with self.subTest(script=script, parent=parent):
                        if parent:
                            path.touch()
                        else:
                            path.symlink_to(target)
                        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
                        if parent:
                            path.unlink()
                            path.parent.rmdir()
                            path.parent.symlink_to(outside, target_is_directory=True)
                        try:
                            self.assertEqual(self.check_script(script, 2, *args, stage=False), [])
                            self.assertIn("refusing symbolic link in " + relative, self.stderr)
                            self.assertNotIn("orbit-secret", self.stderr)
                        finally:
                            (path.parent if parent else path).unlink()

    def test_rust_reexport_can_start_its_tree_on_the_next_line(self):
        self.write_files({"sdk/src/mod.rs": "pub use\n    {std::fmt, std::io};\n"
                          "pub use crate::One;\npub\nuse crate::Two;\n"
                          "pub(crate) // exported here\n\nuse crate::Three;\n"})
        self.check_script("check_module_files.sh", 0)
        self.write_files({"sdk/src/mod.rs": "pub\nuse crate::Two; fn bad() {}\n",
                          "sdk/src/lib.rs": "pub\nfn bad() {}\n"})
        lines = self.check_script("check_module_files.sh", 1)
        self.assertEqual(len(lines), 2)
        self.assertTrue(all("fn bad()" in line for line in lines))

    def test_rename_scans_only_hosts_in_indented_multiline_urls(self):
        self.write_files({
            ".code-generation-config/config/project.toml": (
                '[project]\nname = "orbit"\ndisplay_name = "Orbit"\n'
                'env_prefix = "ORBIT"\nc_prefix = "orbit"\n'
                'base_url_production = """\n    https://api.example.org\n    """\n'
                "base_url_staging = '''\n    https://stage.example.org  \t'''\n"
            ),
            "notes.md": "    Indented text\nBASE_URL_PRODUCTION = https://api.example.org\n"
                        "see api.example.org\nsee stage.example.org\n",
        })
        self.assertEqual(self.check_script("rename.sh", 1, "--check"), [
            "notes.md:3:see api.example.org", "notes.md:4:see stage.example.org",
            "rename-check: 2 occurrence(s) outside the derived-identifier positions",
        ])

    def test_python_adjacent_docstring_literals_and_compact_imports(self):
        self.write_files({
            "a/__init__.py": '("Package " r"docs.")\nfrom .mod import(x, y)\n',
            "b/__init__.py": '((\n    "Package "  # comment\n    u"""docs\n'
                             '    continued""" " here."\n))\nfrom .mod import(\n    x, y,\n)\n',
        })
        self.assertEqual(self.check_script("check_module_files.sh", 0),
                         ["check_module_files: no violations"])

    def test_python_docstring_continuations_cannot_contain_code(self):
        self.write_files({
            "a/__init__.py": '("Package "\n f"{call()}")\n',
            "b/__init__.py": '("Package " b"docs.")\n',
            "c/__init__.py": '("Package "\n call())\n',
            "d/__init__.py": '("Package " "docs.") + call()\n',
        })
        lines = self.check_script("check_module_files.sh", 1)
        self.assertCountEqual([line.split(":", 1)[0] for line in lines],
                              [f"{name}/__init__.py" for name in "abcd"])

    def test_python_explicit_import_continuation_stops_at_blank_or_comment(self):
        self.write_files({
            "a/__init__.py": "import os \\\n# metadata\nprint(1)\n",
            "b/__init__.py": "import os \\\n\nprint(1)\n",
            "c/__init__.py": "import os, \\\n    sys\n",
            "d/__init__.py": "from .mod import (\n# metadata\n    x,\n)\n",
        })
        self.assertCountEqual(self.check_script("check_module_files.sh", 1),
                              [f"{name}/__init__.py:3: print(1)" for name in "ab"])

    def test_python_import_and_all_must_close_before_eof(self):
        self.write_files({
            "a/__init__.py": "from .mod import (\n    x,  # )\n",
            "b/__init__.py": '__all__ = [\n    "x]",  # ]\n',
        })
        self.assertCountEqual(self.check_script("check_module_files.sh", 1), [
            "a/__init__.py:0: unclosed parenthesized import",
            "b/__init__.py:0: unclosed __all__ list",
        ])

    def test_module_files_read_verbatim_paths_and_skip_deleted_files(self):
        directory = self.root / "android/app/src"
        directory.mkdir(parents=True)
        names = ("Dëux.kt", "a=b.kt", "-x.kt", "tab\there.kt", 'quote".kt', "back\\nslash.kt")
        for name in names:
            (directory / name).write_text("class A\nclass B\n", encoding="utf-8")
        (directory / "new\nline.kt").write_text("class A\nclass B\n", encoding="utf-8")
        gone = directory / "Gone.kt"
        gone.write_text("class A\nclass B\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        gone.unlink()
        expected = [f"android/app/src/{name}:2: more than one top-level non-private type declaration"
                    for name in names + ("new\\nline.kt",)]
        self.assertCountEqual(self.check_script("check_module_files.sh", 1, stage=False), expected)
        # With only a deleted tracked file left, the run still ends in its summary.
        for name in names + ("new\nline.kt",):
            (directory / name).unlink()
        gone.write_text("class A\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        gone.unlink()
        self.assertEqual(self.check_script("check_module_files.sh", 0, stage=False),
                         ["check_module_files: no violations"])

    def test_boundaries_read_verbatim_paths(self):
        public = self.root / "web/apps/portal/public"
        public.mkdir(parents=True)
        (public / "café.txt").write_text("text\n", encoding="utf-8")
        self.assertEqual(self.check_script("check_boundaries.sh", 0), ["check-boundaries: OK"])
        source = self.root / "web/apps/portal/src/café.ts"
        source.parent.mkdir(parents=True)
        source.write_text('import { Secret } from "../../../../backend/src"\n', encoding="utf-8")
        lines = self.check_script("check_boundaries.sh", 1)
        self.assertEqual(lines[-1], "check-boundaries: 1 violation(s)")
        self.assertTrue(lines[0].startswith("VIOLATION: web/apps/portal/src/café.ts:1: "
                                            "import specifier '../../../../backend/src'"), lines)
        (public / "a\nb.txt").write_text("text\n", encoding="utf-8")
        self.assertEqual(self.check_script("check_boundaries.sh", 2), [])
        self.assertIn("a tracked path contains a newline", self.stderr)

    def test_kotlin_annotations_preserve_top_level_type_counts(self):
        directory = self.root / "android/app/src/main/kotlin"
        directory.mkdir(parents=True)
        annotations = ('@MyAnn<String>', '@[Suppress("UNUSED")]', '@`MyAnn`',
                       '@field:pkg.`My Ann`<List<String>>("v")', '@[Suppress("v")\n Other([1, 2])]',
                       '@MyAnn<\nList<String>>\n("v")')
        expected = []
        for private in (True, False):
            for index, annotation in enumerate(annotations):
                path = directory / f"Example{index}.kt"
                code = ("private " if private else "") + annotation + " class A\nclass B\n"
                path.write_text(code, encoding="utf-8")
                if not private:
                    expected.append(f"{path.relative_to(self.root)}:{len(code.splitlines())}: "
                                    "more than one top-level non-private type declaration")
            lines = self.check_script("check_module_files.sh", 0 if private else 1)
            self.assertCountEqual(lines, ["check_module_files: no violations"] if private else expected)

    def test_generated_kotlin_banner_with_long_header(self):
        banner = "// This file was autogenerated by some hot garbage in the `uniffi` crate.\n"
        path = self.root / "Bindings.kt"
        path.write_text(banner + "//" + "x" * 10000 + "\n" + "// metadata\n" * 9 + "class A\nclass B\n",
                        encoding="utf-8")
        self.assertEqual(self.check_script("check_module_files.sh", 0), ["check_module_files: no violations"])
        # Only the generator's own banner on the first line marks a generated file: a comment
        # that names uniffi and a generator, or the banner further down, does not.
        loose = "// UniFFI\n" + "//" + "x" * 10000 + "\n" + "// metadata\n" * 9 + "// automatically generated\n"
        for head, line in ((loose, 14), ("// UniFFI bindings, generated by a script\n", 3),
                           ("package x\n" + banner, 4),
                           ("// autogenerated by some hot garbage in the XuniffiY crate\n", 3)):
            with self.subTest(head=head[:40]):
                path.write_text(head + "class A\nclass B\n", encoding="utf-8")
                self.assertEqual(self.check_script("check_module_files.sh", 1),
                                 [f"Bindings.kt:{line}: more than one top-level non-private type declaration"])

    def test_module_files_python_docstrings_and_all_hold_no_code(self):
        valid = {
            "pkg/a/__init__.py": 'r"""Raw doc."""\n__all__ = [\n    "x",  # comment\n    u\'y\', R"z",\n]\n',
            "pkg/b/__init__.py": "U'''Doc {print(1)}.'''\nfrom .m import x\n" + '__all__ = ["x", "a]b", "c#d"]\n',
            # Ordinary one-line docstrings: plain, u-/r- prefixed, and parenthesized.
            "pkg/c/__init__.py": '"Package."\nfrom .m import x\n',
            "pkg/d/__init__.py": "u'Package.'\nfrom .m import x\n",
            "pkg/e/__init__.py": '("Package.")\nfrom .m import x\n',
            "pkg/g/__init__.py": 'r"Package."  # one line\nfrom .m import x\n',
            # Parenthesized triple-quoted one-line docstrings, either quote style.
            "pkg/h/__init__.py": '("""Package docs.""")\nfrom .m import x\n',
            "pkg/i/__init__.py": "('''Package docs.''')\nfrom .m import x\n",
        }
        for name, source in valid.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")
        self.assertEqual(self.check_script("check_module_files.sh", 0), ["check_module_files: no violations"])
        # An f-string or a bytes literal is no docstring, and __all__ lists string literals only.
        invalid = {
            "pkg/f/__init__.py": ('f"""{print(\'x\')}"""\n', 'f"""{print(\'x\')}"""', 1),
            "pkg/rb/__init__.py": ('rb"""x"""\n', 'rb"""x"""', 1),
            "pkg/fone/__init__.py": ('f"Package {1}"\n', 'f"Package {1}"', 1),
            "pkg/bone/__init__.py": ('b"Package."\n', 'b"Package."', 1),
            "pkg/pftriple/__init__.py": ('(f"""Package {1}""")\n', '(f"""Package {1}""")', 1),
            "pkg/pbtriple/__init__.py": ('(b"""Package.""")\n', '(b"""Package.""")', 1),
            "pkg/call/__init__.py": ("__all__ = [print('x')]\n", "__all__ = [print('x')]", 1),
            "pkg/name/__init__.py": ('__all__ = [\n    "x",\n    y,\n]\n', "y,", 3),
            "pkg/fstr/__init__.py": ('__all__ = [f"{x}"]\n', '__all__ = [f"{x}"]', 1),
        }
        for name, (source, _, _) in invalid.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")
        self.assertCountEqual(self.check_script("check_module_files.sh", 1),
                              [f"{name}:{line}: {text}" for name, (_, text, line) in invalid.items()])

    def test_module_files_python_parenthesized_docstring_close_on_later_line(self):
        # Python's AST accepts a parenthesized string as the module docstring when the
        # closing ")" is on a later line, whether "(" shares the string's line or not.
        valid = {
            "pkg/parenline/__init__.py": '(\n    """Package docs."""\n)\nfrom .m import x\n',
            "pkg/parenopen/__init__.py": '("""Package docs."""\n)\nfrom .m import x\n',
            "pkg/parenplain/__init__.py": '(\n    "Package docs."\n)\nfrom .m import x\n',
            "pkg/parencomment/__init__.py": '(  # open\n    """Docs."""\n)  # close\nfrom .m import x\n',
        }
        for name, source in valid.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")
        self.assertEqual(self.check_script("check_module_files.sh", 0),
                         ["check_module_files: no violations"])
        # The parentheses never turn code into a docstring: an f-string, a bytes literal, a
        # call, trailing code after the ")" or an empty pair still fails.
        invalid = {
            "pkg/parenf/__init__.py": ('(\n    f"""Package {1}"""\n)\n', 'f"""Package {1}"""', 2),
            "pkg/parenb/__init__.py": ('(\n    b"""Package."""\n)\n', 'b"""Package."""', 2),
            "pkg/parencall/__init__.py": ("(\n    foo()\n)\n", "foo()", 2),
            "pkg/parentail/__init__.py": ('(\n    """Package."""\n) + 1\n', ") + 1", 3),
            "pkg/parenempty/__init__.py": ("(\n)\n", ")", 2),
        }
        for name, (source, _, _) in invalid.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")
        self.assertCountEqual(self.check_script("check_module_files.sh", 1),
                              [f"{name}:{line}: {text}"
                               for name, (_, text, line) in invalid.items()])

    def test_module_files_python_explicit_continuations(self):
        self.write_files({
            "pkg/a/__init__.py": '"Package " \\\n    "docs."\nfrom .m import x, \\\n    y\n',
            "pkg/b/__init__.py": '"Package \\\ndocs."\n',
        })
        self.check_script("check_module_files.sh", 0)
        self.write_files({
            "pkg/c/__init__.py": "import a, \\\n",
            "pkg/d/__init__.py": "from .m import x, \\\n    y, \\",
            "pkg/e/__init__.py": '"Docs" \\\n    print(1)\n',
        })
        self.assertCountEqual(self.check_script("check_module_files.sh", 1), [
            "pkg/c/__init__.py:0: unfinished import continuation",
            "pkg/d/__init__.py:0: unfinished import continuation",
            "pkg/e/__init__.py:2: print(1)",
        ])

    def test_module_files_python_unfinished_docstring_at_eof(self):
        # A parenthesized docstring still open at EOF (a lone "(" line, or a closed
        # string whose ")" never comes) and an unclosed triple-quote never pass.
        unfinished = {
            "pkg/openparen/__init__.py": ("(\n", "unclosed parenthesized docstring"),
            "pkg/awaitparen/__init__.py": ('("""Package docs."""\n',
                                            "unclosed parenthesized docstring"),
            "pkg/opendoc/__init__.py": ('"""Package docs.\n', "unclosed docstring"),
        }
        for name, (source, _) in unfinished.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")
        self.assertCountEqual(self.check_script("check_module_files.sh", 1),
                              [f"{name}:0: {text}"
                               for name, (_, text) in unfinished.items()])

    def test_module_files_python_nested_parenthesized_docstring(self):
        # Nested parentheses around a docstring close by count: every opener needs its
        # own closer, whether the closers share the docstring line or follow on theirs.
        valid = {
            "pkg/nestok/__init__.py": '(("Package docs."))\nfrom .m import x\n',
            "pkg/nesttriple/__init__.py": '(("""Package docs."""))\nfrom .m import x\n',
            "pkg/nestspaced/__init__.py": '( ( r"""Docs""" ) )\nfrom .m import x\n',
            "pkg/nesttabs/__init__.py": "(\t(\tu'''Package\ndocs.'''\t)\n)\nfrom .m import x\n",
            "pkg/nestlines/__init__.py": '((\n    "Package docs."\n))\nfrom .m import x\n',
            "pkg/nestsplit/__init__.py": '(("Package docs."\n)\n)\nfrom .m import x\n',
        }
        for name, source in valid.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")
        self.assertEqual(self.check_script("check_module_files.sh", 0),
                         ["check_module_files: no violations"])
        # One closer short leaves the docstring unclosed at end of file.
        unfinished = {
            "pkg/nestshort/__init__.py": '(("Package docs.")\n',
            "pkg/nesttripleshort/__init__.py": '(("""Package docs.""")\n',
            "pkg/nestspacedshort/__init__.py": '( ( r"""Docs""" )\n',
        }
        for name, source in unfinished.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source, encoding="utf-8")
        self.assertCountEqual(self.check_script("check_module_files.sh", 1),
                              [f"{name}:0: unclosed parenthesized docstring"
                               for name in unfinished])

    def test_module_files_with_crlf(self):
        files = {
            "src/mod.rs": "pub mod a;\npub use a::Foo;\npub use{std::fmt, std::io};",
            "src/lib.rs": "pub mod a;\nuniffi::setup_scaffolding!();",
            "pkg/__init__.py": '"""Doc."""\nfrom .a import b\n__all__ = ["b"]',
            "subpkg/__init__.py": "from .a import b, \\\n    c",
            "Private.kt": "private\nclass A {}\nclass B {}",
        }
        for name, source in files.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source + "\n", encoding="utf-8", newline="\r\n")
        self.assertEqual(self.check_script("check_module_files.sh", 0), ["check_module_files: no violations"])

        expected = []
        for i, head in enumerate(("class\nA", "@field:\nMyAnn class A", "@\nMyAnn class A", "@pkg.\nMyAnn class A")):
            name = f"Public{i}.kt"
            (self.root / name).write_text(head + " {}\nclass B {}\n", encoding="utf-8", newline="\r\n")
            expected.append(f"{name}:3: more than one top-level non-private type declaration")
        self.assertCountEqual(self.check_script("check_module_files.sh", 1), expected)

    def test_kotlin_backticked_names_mask_structural_characters(self):
        (self.root / "Compact.kt").write_text("class A\nclass`B`\n", encoding="utf-8")
        expected = ["Compact.kt:2: more than one top-level non-private type declaration"]
        for i, symbol in enumerate(("{", "}", ";", "//", "/*")):
            name = f"Names{i}.kt"
            (self.root / name).write_text(f"fun `a {symbol} b`() {{}}\nclass A {{}}\nclass B {{}}\n", encoding="utf-8")
            expected.append(f"{name}:3: more than one top-level non-private type declaration")
        (self.root / "Interpolation.kt").write_text(
            'val s = "${`unclosed { brace`}"\nclass A {}\nclass B {}\n', encoding="utf-8")
        expected.append("Interpolation.kt:3: more than one top-level non-private type declaration")
        self.assertCountEqual(self.check_script("check_module_files.sh", 1), expected)

    def write_project_identity(self, display_name="Acme"):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True, exist_ok=True)
        (cfg / "project.toml").write_text(f'name = "acme"\ndisplay_name = "{display_name}"\nenv_prefix = "ACME"\n'
                                         'c_prefix = "acme"\n', encoding="utf-8")

    def test_rename_display_names_in_their_escaped_forms(self):
        resources = "android/app/src/main/res/values/strings.xml"
        for display_name, allowed, rejected in (
            ("Tom & Acme", {
                resources: '<string name="app_name">Tom &amp; Acme</string>',
                "ios/App/Info.plist": "<key>CFBundleDisplayName</key>\n<string>Tom &amp; Acme</string>",
                "macos/App/Info.plist": "<key>CFBundleName</key>\n<string>Tom &#38; Acme</string>",
                "desktop/packaging/AppxManifest.xml":
                    '<DisplayName>Tom &amp; Acme</DisplayName>\n<uap:VisualElements DisplayName="Tom &amp; Acme"/>',
            }, {
                "docs/notes.md": "Tom &amp; Acme",
                resources: '<string name="app_name">Tom &amp; Acme Pro</string>',
                "ios/App/Info.plist": "<key>CFBundleName</key>\n<string>Tom &amp; Acme</string>",
                "desktop/packaging/AppxManifest.xml": "<DisplayName>Tom &amp; Acme</DisplayName> Acme",
            }),
            ("Acme's", {
                resources: "<string name=\"app_name\">Acme\\'s</string>",
                "android/app/src/main/res/values-cy/strings.xml": '<string name="app_name">"Acme\'s"</string>',
                "ios/App/Info.plist": "<key>CFBundleDisplayName</key>\n<string>Acme&apos;s</string>",
            }, {
                resources: "<string name=\"app_name\">Acme\\'s!</string>",
            }),
        ):
            with self.subTest(display_name=display_name):
                self.write_project_identity(display_name)
                for name, source in allowed.items():
                    path = self.root / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(source + "\n", encoding="utf-8")
                self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
                for name in allowed:
                    (self.root / name).unlink()
                for name, source in rejected.items():
                    path = self.root / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(source + "\n", encoding="utf-8")
                    parts = source.splitlines()
                    self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                                     [f"{name}:{len(parts)}:{parts[-1]}",
                                      "rename-check: 1 occurrence(s) outside the derived-identifier positions"])
                    path.unlink()

    def test_rename_counts_binary_files_and_reads_other_bytes_as_text(self):
        self.write_project_identity()
        docs = self.root / "docs"
        docs.mkdir()
        (docs / "blob.dat").write_bytes(b"head\0The Acme release\n")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        self.assertIn("warning: 1 tracked file(s) with a NUL byte in the first 8 KiB", self.stderr)
        # Invalid UTF-8 and a NUL byte after the first 8 KiB still leave a file in the scan.
        (docs / "latin1.txt").write_bytes(b"caf\xe9 Acme ships\n")
        (docs / "late.txt").write_bytes(b"The Acme release\n" + b"x" * 9000 + b"\n\0tail\n")
        lines = self.check_script("rename.sh", 1, "--check")
        self.assertCountEqual(lines[:-1], ["docs/late.txt:1:The Acme release", "docs/latin1.txt:1:caf� Acme ships"])
        self.assertEqual(lines[-1], "rename-check: 2 occurrence(s) outside the derived-identifier positions")

    def test_rename_skips_generated_swift_with_long_second_line(self):
        self.write_project_identity()
        path = self.root / "ios/swift-sdk/Sources/AcmeSdkFFI/Bindings.swift"
        path.parent.mkdir(parents=True)
        banner = "// This file was autogenerated by some hot garbage in the `uniffi` crate. Acme prose."
        path.write_text(banner + "\n" + "x" * 100_000 + "\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])

    def test_rename_rejects_a_fake_uniffi_banner_and_scans_the_shim(self):
        self.write_project_identity()
        bindings = self.root / "ios/swift-sdk/Sources/AcmeSdkFFI/Bindings.swift"
        bindings.parent.mkdir(parents=True)
        fake = "// autogenerated by some hot garbage in the XuniffiY crate. Acme prose."
        bindings.write_text(fake + "\n" + "x" * 100_000 + "\n", encoding="utf-8")
        shim = self.root / "ios/swift-sdk/Sources/AcmeCoreFFI/shim.c"
        shim.parent.mkdir(parents=True)
        shim.write_text('#include "AcmeCoreFFINamespace.h"\n/* Acme hand-written shim */\n', encoding="utf-8")
        lines = self.check_script("rename.sh", 1, "--check")
        # A loose banner is no generated-file marker, and the hand-written shim is scanned.
        self.assertCountEqual(lines[:-1], [
            f"ios/swift-sdk/Sources/AcmeCoreFFI/shim.c:2:/* Acme hand-written shim */",
            f"ios/swift-sdk/Sources/AcmeSdkFFI/Bindings.swift:1:{fake}",
        ])
        self.assertEqual(lines[-1], "rename-check: 2 occurrence(s) outside the derived-identifier positions")

    def test_rename_desktop_identity_forms_and_quoted_toml_keys(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        (cfg / "project.toml").write_text(
            '[project]\n"name" = "acme"\n\'display_name\' = "Acme"\n"env_prefix" = "ACME"\n'
            '"c_prefix" = "acme"\n', encoding="utf-8")
        desktop = self.root / "desktop/src-tauri/src"
        (desktop / "platform").mkdir(parents=True)
        (desktop / "platform/paths.rs").write_text(
            'pub const APP_DIR_NAME: &str = "acme/desktop";\n', encoding="utf-8")
        (desktop / "platform/single_instance.rs").write_text(
            'pub const MUTEX_NAME: &str = "acme.desktop.instance";\n'
            'pub const PIPE_NAME: &str = r"\\\\.\\pipe\\acme.desktop.instance";\n'
            'pub const LOCK_FILE_NAME: &str = "acme.desktop.lock";\n'
            'pub const SOCKET_NAME: &str = "acme.desktop.sock";\n', encoding="utf-8")
        (desktop / "app").mkdir()
        (desktop / "app/composition_root.rs").write_text(
            'const NOTIFICATION_TITLE: &str = "Acme";\n', encoding="utf-8")
        nsis = self.root / "desktop/packaging/installer.nsi"
        nsis.parent.mkdir(parents=True)
        nsis.write_text('!define APP_MUTEX "acme.desktop.instance"\n', encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        # A longer identifier or a backup suffix is not the derived position.
        for source in ('const APP_DIR_NAME: &str = "acme/desktop.bak";\n',
                       'const SOCKET_NAME: &str = "acme.desktop.sock.bak";\n'):
            path = desktop / "platform" / "negative.rs"
            path.write_text(source, encoding="utf-8")
            self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                             [f"desktop/src-tauri/src/platform/negative.rs:1:{source.rstrip()}",
                              "rename-check: 1 occurrence(s) outside the derived-identifier positions"])
            path.unlink()

    def test_rename_platform_display_names(self):
        self.write_project_identity()
        app_name = '<string name="app_name">Acme</string>'
        display = "<key>CFBundleDisplayName</key>\n<string>Acme</string>"
        bundle = "<key>CFBundleName</key>\n<string>Acme</string>"
        resources = "android/app/src/main/res"
        allowed = {
            f"{resources}/values/strings.xml": app_name,
            f"{resources}/values-cy/strings.xml": '  <string translatable="false" name = "app_name">Acme</string>  ',
            "android/wear/src/main/res/values/strings.xml": '<string name="app_name" translatable="false">Acme</string>',
            "ios/App/Info.plist": display,
            "watchos/Info.plist": display,
            "macos/App/Info.plist": display + "\n" + bundle,
        }
        for name, source in allowed.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source + "\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])

        rejected = {
            "docs/notes.md": "app_name: Acme",
            "android/app/Name.kt": 'val app_name = "Acme"',
            "docs/strings.xml": app_name,
            f"{resources}/values/other.xml": '<string name="title">Acme</string>',
            f"{resources}/values/namespaced.xml": '<string name="title" tools:name="app_name">Acme</string>',
            "ios/Other/Info.plist": bundle,
            "watchos/Other/Info.plist": bundle,
            "docs/Info.plist": display,
        }
        for name, source in rejected.items():
            with self.subTest(name=name):
                path = self.root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source + "\n", encoding="utf-8")
                lines = self.check_script("rename.sh", 1, "--check")
                parts = source.splitlines()
                self.assertEqual(lines, [f"{name}:{len(parts)}:{parts[-1]}",
                                         "rename-check: 1 occurrence(s) outside the derived-identifier positions"])
                path.unlink()

    def test_apple_release_names_in_build_files(self):
        self.write_project_identity()
        forms = ["Acme-DeveloperID.entitlements", "Acme-MAS.entitlements", "Acme.xcarchive", "Acme.app", "Acme.zip"]
        forms += [name + suffix for name in ("Acme", "AcmeWatch")
                  for suffix in (".xcodeproj", ".xcworkspace", ".xctestplan", ".entitlements")]
        build = self.root / "Justfile"
        allowed = forms + ["acme.app.android", "acme.app.feature", "acme.app.feature.debug",
                           "acme.xcscheme", "acme-watch.xcscheme", "acme-watch", "Watch/AcmeWatch.app",
                           "xcodebuild -scheme acme-watch -testPlan AcmeWatch", "AcmeWatchShell",
                           "acme.sdk", "acme.sdk.android", "acme.wear", "acme.wear.feature.debug",
                           "acme.desktop", "acme.graphics.library", "acme.sdk.bakery"]
        build.write_text("\n".join(allowed) + "\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        rejected = [form + ".bak" for form in forms] + [
            "acme.app.bak", "acme.app", "acme.xcscheme.bak", "acme-watch.xcscheme.bak",
            "MyAcme.app", "foo-Acme.zip", "foo-acme.app.android",
            "foo-AcmeWatch.xcodeproj", "xcodebuild -testPlan AcmeWatch.bak", "acmeWatch", "ACMEWATCH",
            "acme.zip", "acme.xcarchive", "acme.xcodeproj", "ACME.ZIP", "Acme.xcscheme", "Acme-watch.xcscheme",
            "acme.app.android.bak", "acme.app.bak.android", "foo-acme.sdk", "acme.sdk.bak",
            "acme.wear.bak", "acme.desktop.bak", "acme.graphics.library.bak", "acme.sdk.debug.bak",
            "acme.sdk.bak.debug", "foo-acme.wear", "foo-acme.desktop", "foo-acme.graphics.library",
        ]
        prose = forms + ["The Acme release.", "acme.app", "acme-watch", "xcodebuild -scheme acme-watch"]
        build.write_text("\n".join(rejected) + "\n", encoding="utf-8")
        (self.root / "notes.md").write_text("\n".join(prose) + "\n", encoding="utf-8")
        lines = self.check_script("rename.sh", 1, "--check")
        self.assertCountEqual(lines[:-1], [f"{file}:{line}:{value}" for file, values in
                              (("Justfile", rejected), ("notes.md", prose)) for line, value in enumerate(values, 1)])

    def test_kotlin_annotation_and_newline_token_boundaries(self):
        declarations = (
            "data@MyAnn class A(val x: Int)\nclass B {}",
            "public@MyAnn class A {}\nclass B {}",
            "data@MyAnn()class A(val x: Int)\nclass B {}",
            "public@MyAnn<Int>class A {}\nclass B {}",
            "internal@MyAnn object A\nobject B",
            "class\nA {}\nclass\nB {}",
            "@ MyAnn class A {}\nclass B {}",
            "@field: [MyAnn] class A {}\nclass B {}",
            "@field :MyAnn class A {}\nclass B {}",
            "@field : [MyAnn] class A {}\nclass B {}",
            "@pkg . MyAnn class A {}\nclass B {}",
            "@field:\nMyAnn class A {}\nclass B {}",
            "@\nMyAnn class A {}\nclass B {}",
            "@field\n : pkg\n .\n MyAnn class A {}\nclass B {}",
            "interface\nA {}\nobject\nB {}",
        )
        expected = []
        for private in (True, False):
            for i, declaration in enumerate(declarations):
                if private:
                    declaration = "private " + re.sub(r"^(?:public|internal)", "", declaration)
                name = f"Types{i}.kt"
                (self.root / name).write_text(declaration + "\n", encoding="utf-8")
                if not private:
                    expected.append(f"{name}:{len(declaration.splitlines())}: "
                                    "more than one top-level non-private type declaration")
            lines = self.check_script("check_module_files.sh", 0 if private else 1)
            self.assertCountEqual(lines, ["check_module_files: no violations"] if private else expected)

    def test_kotlin_non_ascii_names_and_root_generated_folder(self):
        directory = self.root / "android/app/src"
        directory.mkdir(parents=True)
        (directory / "Greek.kt").write_text("class Καλημέρα\nclass 世界\n", encoding="utf-8")
        (directory / "Annotated.kt").write_text("@Ünïcode class A\nobject B\n", encoding="utf-8")
        (directory / "Single.kt").write_text("class Ñu\ntypealias Ω = Int\nprivate class Π\n", encoding="utf-8")
        for folder in ("generated", "src/generated"):
            (self.root / folder).mkdir(parents=True)
            (self.root / folder / "Bindings.kt").write_text("class A\nclass B\n", encoding="utf-8")
        expected = [f"android/app/src/{name}.kt:2: more than one top-level non-private type declaration"
                    for name in ("Greek", "Annotated")]
        for locale in ("C", "en_US.UTF-8"):
            with self.subTest(locale=locale), mock.patch.dict(os.environ, {"LC_ALL": locale}):
                self.assertCountEqual(self.check_script("check_module_files.sh", 1), expected)

    def test_module_files_byte_order_marks_multi_dollar_strings_and_root_files(self):
        sources = {
            "android/app/src/Bom.kt": codecs.BOM_UTF8 + b"class A\nclass B\n",
            # After n dollar signs, a string interpolates only after n of them: its ${ is text.
            "android/app/src/Multi.kt": b'class A\nval s = $$"cost: ${"\nclass B\nclass C\n',
            "android/app/src/MultiRaw.kt": b'class A\nval s = $$"""x ${ y"""\nclass B\n',
            "android/app/src/MultiInterpolation.kt": b'class A\nval s = $$"a $${f("}")} b"\nclass B\n',
            "android/app/src/Interpolation.kt": b'class A\nval s = "a ${"}"}"\n',
            "sdk/src/a/mod.rs": "mod é;\npub use é::Y;\n".encode(),
            "sdk/src/b/mod.rs": codecs.BOM_UTF8 + b"mod x;\nmod r#type;\n",
            "workers/w/src/w/__init__.py": codecs.BOM_UTF8 + b'"""Doc."""\n',
            "mod.rs": b"pub fn f() {}\n",
            "lib.rs": b"pub fn g() {}\n",
            "__init__.py": b"x = 1\n",
        }
        for name, data in sources.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        expected = [f"android/app/src/{name}: more than one top-level non-private type declaration"
                    for name in ("Bom.kt:2", "Multi.kt:3", "MultiRaw.kt:3", "MultiInterpolation.kt:3")]
        expected += ["mod.rs:1: pub fn f() {}", "lib.rs:1: pub fn g() {}", "__init__.py:1: x = 1"]
        for locale in ("C", "en_US.UTF-8"):
            with self.subTest(locale=locale), mock.patch.dict(os.environ, {"LC_ALL": locale}):
                self.assertCountEqual(self.check_script("check_module_files.sh", 1), expected)
                # In a UTF-8 locale, awk used to stop at a non-ASCII byte (towc: multibyte conversion failure).
                self.assertNotIn("awk:", self.stderr)
                self.assertIn("check_module_files: 7 violation(s); a module file only names its children (L-148)",
                              self.stderr)

    def assert_stops_on_signals(self, argv, late=None, delay=0.2):
        """Signal the gate once its temp entry (or the file `late` inside its temp folder)
        exists: it must end at once, print nothing and leave no temp file.

        SIGTERM and SIGHUP go to the gate and must end it by the signal. SIGINT goes to its
        process group, as a terminal sends it. On Linux bash 5.2 sometimes lets it go (wait and
        cooperative exit): the gate then finishes the scan exactly as an unsignalled run does,
        which is also allowed there. bash 5.2 can also receive a signal inside a
        command-substitution parse, where it cannot parse the trap: exit 2 with that parser
        message, no output."""
        def default_signals():
            # A background job can inherit an ignored signal, which bash then cannot trap.
            for number in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
                signal.signal(number, signal.SIG_DFL)

        def gate_entries(tmp):
            # macOS /usr/bin/git creates an xcrun_db cache in TMPDIR; it is not a gate
            # temp entry and must not count as one appearing or being left behind.
            return [name for name in os.listdir(tmp) if name != "xcrun_db"]

        stack = Path(check_config.__file__).resolve().parent.parent
        env = {**os.environ, "HACHI_STACK_ROOT": str(stack)}
        with tempfile.TemporaryDirectory() as tmp:
            control = subprocess.run(["bash", *argv], cwd=self.root, env={**env, "TMPDIR": tmp},
                                     capture_output=True, text=True)
        for number in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
            with self.subTest(gate=Path(argv[0]).name, signal=number.name), \
                    tempfile.TemporaryDirectory() as tmp:
                process = subprocess.Popen(["bash", *argv], cwd=self.root, env={**env, "TMPDIR": tmp},
                                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                           start_new_session=True, preexec_fn=default_signals)
                deadline = time.monotonic() + 120
                while (process.poll() is None and time.monotonic() < deadline and
                       not (gate_entries(tmp) if late is None else
                            any((Path(tmp) / folder / late).exists() for folder in gate_entries(tmp)))):
                    time.sleep(0.01)
                time.sleep(delay)
                if number == signal.SIGINT:
                    os.killpg(process.pid, number)
                else:
                    process.send_signal(number)
                out, err = process.communicate(timeout=120)
                outcome = (process.returncode, out, err)
                parse_race = process.returncode == 2 and "unexpected EOF while looking for matching" in err
                # Only Linux bash 5.2 is known to let the SIGINT go; elsewhere the gate must
                # end by the signal.
                let_go = (number == signal.SIGINT and sys.platform.startswith("linux") and
                          (process.returncode, out) == (control.returncode, control.stdout))
                self.assertTrue(process.returncode == -number or parse_race or let_go, outcome)
                if not let_go:
                    self.assertEqual(out, "", outcome)
                self.assertEqual(gate_entries(tmp), [])

    def test_module_files_stop_at_once_on_a_signal(self):
        directory = self.root / "android/app/src"
        directory.mkdir(parents=True)
        for n in range(600):
            (directory / f"F{n}.kt").write_text(f"class F{n}\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        # The file list appears just before the scan, which takes seconds for 600 files.
        stack = Path(check_config.__file__).resolve().parent.parent
        self.assert_stops_on_signals([str(stack / "repo-scripts/check_module_files.sh")])

    def test_boundaries_and_rename_stop_at_once_on_a_signal(self):
        # A trap that only removed the temp folder let the scan go on without its lists and end
        # in a false OK; each gate must end with the signal instead.
        self.write_project_identity()
        for n in range(300):
            path = self.root / f"c/src/f{n}.c"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("#include <stdio.h>\n" + "int acme_core_%d;\n" % n * 300, encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        scripts = Path(check_config.__file__).resolve().parent.parent / "repo-scripts"
        # Each gate is signalled once the file named here exists: the C include scan is about to
        # start, or the content scan has begun (90,000 allowed hits are still to be decided).
        self.assert_stops_on_signals([str(scripts / "check_boundaries.sh")], "include_prefixes", 0.05)
        self.assert_stops_on_signals([str(scripts / "rename.sh"), "--check"], "hits.1", 0.05)

    def test_gates_fail_when_git_cannot_read_the_index(self):
        self.write_project_identity()
        (self.root / "Two.kt").write_text("class A\nclass B\n", encoding="utf-8")
        (self.root / "notes.md").write_text("The Acme release\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        self.check_script("check_module_files.sh", 1, stage=False)
        self.check_script("rename.sh", 1, "--check", stage=False)
        (self.root / ".git/index").write_bytes(b"not an index")
        for name, args in (("check_module_files.sh", ()), ("rename.sh", ("--check",))):
            with self.subTest(name=name):
                self.assertEqual(self.check_script(name, 2, *args, stage=False), [])
                self.assertIn("git ls-files failed", self.stderr)

    def test_cargo_rows_keep_manifests_named_with_tabs_or_assignments(self):
        manifest = ('[package]\nname = "orders-domain"\nversion = "0.1.0"\n\n[dependencies]\n'
                    'shared-api-presentation = { path = "../../../../contracts/crates/shared/api/presentation" }\n')
        tab = self.root / "sdk/crates/or\tders/domain/Cargo.toml"
        tab.parent.mkdir(parents=True)
        tab.write_text(manifest, encoding="utf-8")
        assigned = self.root / "w=x/Cargo.toml"
        assigned.parent.mkdir(parents=True)
        assigned.write_text(manifest.replace("../../../../contracts/crates/shared/api/presentation",
                                             "../sdk/crates/core/domain"), encoding="utf-8")
        lines = self.check_script("check_boundaries.sh", 1)
        self.assertIn("VIOLATION: sdk/crates/or\tders/domain/Cargo.toml:6: sdk manifest references "
                      "shared-api-presentation (via 'shared-api-presentation') (forbidden everywhere in sdk/ under "
                      "S-66; use shared-api-infrastructure in shared-gateway-infrastructure only) "
                      "([forbidden_edges] wire_crate_importers)", lines)
        self.assertTrue(any(line.startswith("VIOLATION: w=x/Cargo.toml:6: cross-workspace path") for line in lines),
                        lines)

    def test_rename_reads_toml_strings_and_any_file_name(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        resources = self.root / "android/app/src/main/res/values/strings.xml"
        resources.parent.mkdir(parents=True)
        plist = self.root / "ios/App/Info.plist"
        plist.parent.mkdir(parents=True)
        for display_name, android, apple in (
            (r'"Acme \"Plus\""', r'Acme \"Plus\"', "Acme &quot;Plus&quot;"),
            (r'"Acme É"', "Acme É", "Acme &#201;"),
            ("'Acme Labs'", "Acme Labs", "Acme Labs"),
        ):
            with self.subTest(display_name=display_name):
                (cfg / "project.toml").write_text(f'name = "acme"\ndisplay_name = {display_name}\n'
                                                  'env_prefix = "ACME"\nc_prefix = "acme"\n', encoding="utf-8")
                resources.write_text(f'<string name="app_name">{android}</string>\n', encoding="utf-8")
                plist.write_text(f"<key>CFBundleDisplayName</key>\n<string>{apple}</string>\n", encoding="utf-8")
                self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        resources.unlink()
        plist.unlink()
        self.write_project_identity()
        for name in ("notes::draft.txt", "-", "a=b.txt"):
            with self.subTest(name=name):
                (self.root / name).write_text("acme\n", encoding="utf-8")
                self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                                 [f"{name}:1:acme",
                                  "rename-check: 1 occurrence(s) outside the derived-identifier positions"])
                (self.root / name).unlink()

    def test_rename_reads_android_and_appx_positions_as_xml(self):
        self.write_project_identity("Acme Labs")
        resources = "android/app/src/main/res"
        appx = "desktop/packaging/AppxManifest.xml"
        allowed = {
            f"{resources}/values/strings.xml": "<string name='app_name'>Acme    Labs</string>",
            f"{resources}/values-cy/strings.xml": '<string name = "app_name" >  Acme\tLabs  </string >',
            f"{resources}/values-de/strings.xml": r'<string name="app_name">Acme  Labs\ </string>',
            appx: ("<uap:VisualElements DisplayName='Acme Labs'/>\n<Application DisplayName = \"Acme Labs\">\n"
                   '<uap:VisualElements\n    DisplayName="Acme Labs"\n    Description="x"/>\n'
                   "<DisplayName >Acme Labs</DisplayName >"),
        }
        for name, source in allowed.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source + "\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        for name in allowed:
            (self.root / name).unlink()
        rejected = {
            appx: ['<Description>DisplayName="Acme Labs"</Description>', '<!-- DisplayName="Acme Labs" -->',
                   "<![CDATA[ DisplayName='Acme Labs' ]]>", "<uap:VisualElements Name='Acme Labs'/>",
                   '<uap:VisualElements DisplayName="x" Description="Acme Labs"/>'],
            f"{resources}/values/strings.xml": ['<string name="app_name">"Acme    Labs"</string>',
                                                '<string name="app_name">Acme\\nLabs</string>'],
        }
        for name, sources in rejected.items():
            for source in sources:
                with self.subTest(source=source):
                    path = self.root / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(source + "\n", encoding="utf-8")
                    # The name and the display name are scanned as separate values.
                    hits = sum(value in source.lower() for value in ("acme", "acme labs"))
                    self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                                     [f"{name}:1:{source}"] * hits +
                                     [f"rename-check: {hits} occurrence(s) outside the derived-identifier positions"])
                    path.unlink()


    def test_rename_reads_unicode_escapes_as_aapt2_does(self):
        # aapt2 reads a \uXXXX escape as one escaped character: a space, a newline or a
        # quote it yields is kept, never folded, trimmed or read as a quote mark.
        u = "\\u"
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        resources = self.root / "android/app/src/main/res/values/strings.xml"
        resources.parent.mkdir(parents=True)
        for display_name, text, allowed in (
            ("Acme Labs", f"Acme{u}0020{u}0020Labs", False),
            ("Acme Labs", f"Acme{u}000aLabs", False),
            ("Acme Labs", f"Acme{u}0022 Labs", False),
            ("Acme Labs", f"Acme Labs{u}0020", False),
            ("AcmeA", f"Acme\\{u}0041", False),
            ("Acme Labs", f"Acme{u}0020Labs", True),
            ('Acme "Plus"', f"Acme {u}0022Plus{u}0022", True),
            ("AcmeA", "Acme&#92;u0041", True),
        ):
            with self.subTest(display_name=display_name, text=text):
                (cfg / "project.toml").write_text(f"name = 'acme'\ndisplay_name = '{display_name}'\n"
                                                  "env_prefix = 'ACME'\nc_prefix = 'acme'\n", encoding="utf-8")
                source = f'<string name="app_name">{text}</string>'
                resources.write_text(source + "\n", encoding="utf-8")
                if allowed:
                    self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
                    continue
                hits = sum(value in source.lower() for value in {"acme", display_name.lower()})
                self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                                 [f"android/app/src/main/res/values/strings.xml:1:{source}"] * hits +
                                 [f"rename-check: {hits} occurrence(s) outside the derived-identifier positions"])

    def test_rename_accepts_a_base_url_that_rustfmt_moves_below_its_constant(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        (cfg / "project.toml").write_text(
            'name = "acme"\ndisplay_name = "Acme"\nenv_prefix = "ACME"\nc_prefix = "acme"\n'
            'base_url_production = "https://api.acme-cloud.example.com/v1"\n'
            'base_url_staging = "https://staging.acme-cloud.example.com/v1"\n', encoding="utf-8")
        constants = self.root / "sdk/crates/shared/common/domain/src/constants/environment_constants.rs"
        constants.parent.mkdir(parents=True)
        constants.write_text('pub const BASE_URL_PRODUCTION: &str =\n    "https://api.acme-cloud.example.com/v1";\n'
                             'pub const BASE_URL_STAGING: &str =\n    "https://staging.acme-cloud.example.com/v1";\n',
                             encoding="utf-8")
        defaults = self.root / "backend/crates/config/src/defaults.rs"
        defaults.parent.mkdir(parents=True)
        defaults.write_text('const DEFAULT_DEVICE_LINK_URL: &str =\n    "https://api.acme-cloud.example.com/link";\n',
                            encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        # The host passes only as the lone literal directly below a line that names its key.
        url = '    "https://api.acme-cloud.example.com/v1";'
        for name, source in (
            ("sdk/src/other.rs", f"pub const OTHER: &str =\n{url}"),
            ("sdk/src/gap.rs", f"pub const BASE_URL_PRODUCTION: &str =\n\n{url}"),
            ("sdk/src/comment.rs", f"pub const BASE_URL_PRODUCTION: &str =\n{url} // acme"),
            ("docs/config.md", f"BASE_URL_PRODUCTION =\n{url}"),
        ):
            with self.subTest(name=name):
                path = self.root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source + "\n", encoding="utf-8")
                lines = source.splitlines()
                # The project name and the production host are scanned as separate values.
                self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                                 [f"{name}:{len(lines)}:{lines[-1]}"] * 2 +
                                 ["rename-check: 2 occurrence(s) outside the derived-identifier positions"])
                path.unlink()

    def test_rename_decodes_toml_hex_escapes(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        # TOML 1.1 reads \x41 as A, so the display name is AcmeA.
        (cfg / "project.toml").write_text('name = "orbit"\ndisplay_name = "Acme\\x41"\nenv_prefix = "ORBIT"\n'
                                          'c_prefix = "orbit"\n', encoding="utf-8")
        (self.root / "notes.md").write_text("the AcmeA app\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                         ["notes.md:1:the AcmeA app",
                          "rename-check: 1 occurrence(s) outside the derived-identifier positions"])

    def test_rename_reads_identity_from_its_table_and_triple_quoted_urls(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        notes = self.root / "docs/notes.md"
        notes.parent.mkdir(parents=True)
        # An earlier table that also sets display_name never supplies the identity:
        # its value is plain text for the scan, and the project display name is not.
        (cfg / "project.toml").write_text(
            '[meta]\ndisplay_name = "Zebra"\n'
            '[project]\nname = "orbit"\ndisplay_name = "Orbit Labs"\n'
            'env_prefix = "ORBIT"\nc_prefix = "orbit"\n', encoding="utf-8")
        notes.write_text("the Zebra release\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        notes.write_text("the Orbit Labs release\n", encoding="utf-8")
        # The project name and the display name are scanned as separate values.
        self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                         ["docs/notes.md:1:the Orbit Labs release"] * 2 +
                         ["rename-check: 2 occurrence(s) outside the derived-identifier positions"])
        notes.unlink()
        # A triple-quoted production URL still gives its host to the scan, in the
        # one-line basic form, over several lines, and as a literal string.
        for url in ('"""https://api.zebra-cloud.example.com/v1"""',
                    '"""\nhttps://api.zebra-cloud.example.com/v1\n"""',
                    "'''https://api.zebra-cloud.example.com/v1'''"):
            with self.subTest(url=url):
                (cfg / "project.toml").write_text(
                    '[project]\nname = "orbit"\ndisplay_name = "Orbit"\n'
                    'env_prefix = "ORBIT"\nc_prefix = "orbit"\n'
                    f"base_url_production = {url}\n", encoding="utf-8")
                notes.write_text("see api.zebra-cloud.example.com\n", encoding="utf-8")
                self.assertEqual(
                    self.check_script("rename.sh", 1, "--check"),
                    ["docs/notes.md:1:see api.zebra-cloud.example.com",
                     "rename-check: 1 occurrence(s) outside the derived-identifier positions"])
                notes.unlink()

    def test_rename_scans_hosts_in_multiline_urls_with_crlf(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        (self.root / "notes.md").write_text("see api.example.com\n", encoding="utf-8")
        for url in ('"""\nhttps://api.example.com\n"""',
                    "'''\nhttps://api.example.com\n'''",
                    '"""\nhttps://api.\\\n  example.com\n"""'):
            with self.subTest(url=url):
                (cfg / "project.toml").write_text(
                    '[project]\nname = "orbit"\ndisplay_name = "Orbit"\n'
                    'env_prefix = "ORBIT"\nc_prefix = "orbit"\n'
                    f"base_url_production = {url}\n", encoding="utf-8", newline="\r\n")
                self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                                 ["notes.md:1:see api.example.com",
                                  "rename-check: 1 occurrence(s) outside the derived-identifier positions"])

    def test_rename_keeps_empty_quoted_table_names_distinct(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        (self.root / "notes.md").write_text("Zebra\nMoonrise\n", encoding="utf-8")
        for table in ("project", "identity"):
            with self.subTest(table=table):
                (cfg / "project.toml").write_text(
                    f'[{table}.""]\ndisplay_name = "Zebra"\n'
                    f'[{table}]\nname = "orbit"\ndisplay_name = "Moonrise"\n'
                    'env_prefix = "ORBIT"\nc_prefix = "orbit"\n', encoding="utf-8")
                self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                                 ["notes.md:2:Moonrise",
                                  "rename-check: 1 occurrence(s) outside the derived-identifier positions"])

    def test_rename_requires_identity_fields_directly_in_their_table(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        for header in ('[project.""]', '[""]', '[[project]]'):
            with self.subTest(header=header):
                (cfg / "project.toml").write_text(
                    f'{header}\nname = "orbit"\ndisplay_name = "Orbit"\n'
                    'env_prefix = "ORBIT"\nc_prefix = "orbit"\n', encoding="utf-8")
                self.assertEqual(self.check_script("rename.sh", 2, "--check"), [])
                self.assertIn("must set name, display_name, env_prefix and c_prefix", self.stderr)

    def test_rename_reads_inline_identity_tables_and_skips_nested_values(self):
        cfg = self.root / ".code-generation-config/config"
        cfg.mkdir(parents=True)
        (cfg / "project.toml").write_text(
            'project = { meta = { name = "Zebra" }, tags = ["},#", { name = "Lily" }], '
            'enabled = true, "name" = "orbit", display_name = "Moonrise", '
            'base_url_production = "https://api.example.com" }\n'
            'identity = { display_name = "Willow", env_prefix = "ORBIT" }\n'
            'c_prefix = "orbit"\n', encoding="utf-8")
        (self.root / "notes.md").write_text(
            "Zebra Lily Willow\norbit\nMoonrise\napi.example.com\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                         ["notes.md:2:orbit", "notes.md:3:Moonrise", "notes.md:4:api.example.com",
                          "rename-check: 3 occurrence(s) outside the derived-identifier positions"])

    def test_rename_fails_when_a_tracked_file_is_missing(self):
        self.write_project_identity()
        self.write_files({"docs/n.md": "text\n"})
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        (self.root / "docs/n.md").unlink()
        self.assertEqual(self.check_script("rename.sh", 2, "--check", stage=False), [])
        self.assertIn("cannot read tracked file docs/n.md", self.stderr)

    def test_rename_fails_when_a_tracked_file_cannot_be_read(self):
        if os.geteuid() == 0:
            self.skipTest("root reads a file with mode 000")
        self.write_project_identity("Acme Labs")
        note = self.root / "docs/n.md"
        note.parent.mkdir()
        note.write_text("the Acme Labs app\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        self.check_script("rename.sh", 1, "--check", stage=False)
        note.chmod(0)
        self.addCleanup(note.chmod, 0o644)
        self.assertEqual(self.check_script("rename.sh", 2, "--check", stage=False), [])
        self.assertIn("rename.sh: cannot read tracked file docs/n.md: Permission denied", self.stderr)

    def test_rename_keeps_a_newline_in_a_file_name_inside_its_hit(self):
        self.write_project_identity()
        (self.root / "new\nline.txt").write_text("acme\n", encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                         ["new\\nline.txt:1:acme",
                          "rename-check: 1 occurrence(s) outside the derived-identifier positions"])
        (self.root / "new\nline.txt").unlink()
        # A file whose name only ends in a resource path is not that resource.
        resources = self.root / "notes\nandroid/app/src/main/res/values/strings.xml"
        resources.parent.mkdir(parents=True)
        resources.write_text('<string name="app_name">Acme</string>\n', encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                         ['notes\\nandroid/app/src/main/res/values/strings.xml:1:<string name="app_name">Acme</string>',
                          "rename-check: 1 occurrence(s) outside the derived-identifier positions"])

    def test_rename_reads_multiline_appx_attributes_and_instructions(self):
        self.write_project_identity("Acme Labs")
        appx = self.root / "desktop/packaging/AppxManifest.xml"
        appx.parent.mkdir(parents=True)
        # An attribute can span lines, and XML reads a newline in its value as a space.
        appx.write_text('<uap:VisualElements DisplayName=\n    "Acme Labs"\n    Description="x"/>\n'
                        '<Application DisplayName="Acme\nLabs"/>\n', encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 0, "--check"), ["rename-check: OK"])
        # A processing instruction ends only at ?>, so an element inside it is no position.
        appx.write_text('<?note a="x>"\n<DisplayName>Acme Labs</DisplayName>\n?>\n', encoding="utf-8")
        self.assertEqual(self.check_script("rename.sh", 1, "--check"),
                         ["desktop/packaging/AppxManifest.xml:2:<DisplayName>Acme Labs</DisplayName>"] * 2 +
                         ["rename-check: 2 occurrence(s) outside the derived-identifier positions"])

class ManifestCoverageTests(unittest.TestCase):
    def fill_marker_fixture(self, root):
        app, stack = root / "app", root / "stack"
        shutil.copytree(scripts_dir.parent / "templates", stack / "templates")
        registry = stack / check_config.REGISTRY_FILE
        registry.parent.mkdir(parents=True)
        shutil.copyfile(scripts_dir.parent / check_config.REGISTRY_FILE, registry)
        shutil.copytree(scripts_dir.parent / "examples/library", app)
        return app, stack

    def test_linked_override_is_checked_under_its_logical_name(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.fill_marker_fixture(Path(tmp))
            (stack / "rust-sdk/design-rules").mkdir(parents=True)
            relative = "product/overrides/rust-sdk/design-rules/extra.toml"
            link = app / relative
            link.parent.mkdir(parents=True)
            (app / "drafts").mkdir()
            marker = "confirm"
            (app / "drafts/rule.txt").write_text(f"# [{marker}] undecided\nbroken = [", encoding="utf-8")
            link.symlink_to("../../../../drafts/rule.txt")
            ctx = check_config.Context(app, stack_root=stack)
            for check in (check_config.check_toml_parse, check_config.check_overrides,
                          check_config.check_confirm_markers):
                with self.subTest(check=check.__name__):
                    failures = check(ctx).failures
                    self.assertTrue(any(line.startswith(relative + ":") for line in failures), failures)

    def test_onboarding_covers_hidden_templates_and_ignores_tooling_artifacts(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.fill_marker_fixture(Path(tmp))
            root = stack / "templates/product"
            self.assertEqual(check_config.check_fill_markers(check_config.Context(app, stack_root=stack)).failures, [])
            for name in (".DS_Store", "Thumbs.db", ".rules.md.swp", ".swp", "notes.tmp",
                         "draft.md~", "__pycache__/index", ".git/index"):
                (root / name).parent.mkdir(exist_ok=True)
                (root / name).touch()
            names = ("policy.toml", ".policy.toml", ".rules.md", ".gitkeep", ".hidden/notes.md")
            for name in names:
                (root / name).parent.mkdir(exist_ok=True)
                (root / name).touch()
            failures = check_config.check_fill_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertCountEqual(failures, [f"templates/product/{name}: not listed in templates/onboarding.toml"
                                             for name in names])

    def test_fill_markers_include_tooling_names_and_directory_errors(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.fill_marker_fixture(Path(tmp))
            names = ("product/.meta.json", "product/compliance/.gitkeep", "config/__pycache__/notes.md")
            for name in names:
                (app / name).parent.mkdir(parents=True, exist_ok=True)
                (app / name).write_text("[fill] unanswered", encoding="utf-8")
            private = app / "product/private"
            private.mkdir()
            scandir = os.scandir

            def deny_private(path):
                if Path(path) == private:
                    raise PermissionError(13, "Permission denied", str(path))
                return scandir(path)

            with mock.patch.object(os, "scandir", deny_private):
                ctx = check_config.Context(app, stack_root=stack)
                failures = check_config.check_fill_markers(ctx).failures
            self.assertCountEqual([line.split(":")[0] for line in failures], [*names, "product/private"])
            self.assertIn("Permission denied", "\n".join(failures))

    def test_optional_repo_scripts_distinguish_missing_and_inaccessible_copies(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack, repo = Path(tmp) / "stack", Path(tmp) / "repo"
            source, copies = stack / "repo-scripts", repo / "scripts"
            source.mkdir(parents=True)
            (source / "rename.sh").write_bytes(b"shipped")
            repo.mkdir()
            ctx = check_config.Context(repo / "app", stack_root=stack)

            def compare():
                result = check_config.Result("registry")
                check_config.check_repo_scripts(ctx, result)
                return result.failures

            self.assertEqual(compare(), [])
            copies.write_bytes(b"not a directory")
            self.assertEqual(compare(), [])
            copies.unlink()
            copies.mkdir()
            self.assertEqual(compare(), [])
            (copies / "rename.sh").write_bytes(b"different")
            copies.chmod(0o755)
            self.assertIn("differs from", compare()[0])
            if os.geteuid() != 0:
                copies.chmod(0)
                try:
                    failures = compare()
                    self.assertIn("scripts/rename.sh: cannot inspect", failures[0])
                    self.assertIn("Permission denied", failures[0])
                finally:
                    copies.chmod(0o755)
            self.assertIn("differs from", compare()[0])
            original = Path.lstat

            def fail_inspection(path):
                if path == copies / "rename.sh":
                    raise OSError(5, "Input/output error", str(path))
                return original(path)

            with mock.patch.object(Path, "lstat", fail_inspection):
                self.assertIn("Input/output error", compare()[0])

    def test_repo_script_comparison_refuses_links_before_reading(self):
        for shipped in (False, True):
            for directory in (False, True):
                with self.subTest(shipped=shipped, directory=directory), tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    stack, repo = root / "stack", root / "repo"
                    source, copies = stack / "repo-scripts", repo / "scripts"
                    external = root / "outside"
                    for folder in (source, copies, external):
                        folder.mkdir(parents=True)
                        (folder / "rename.sh").write_bytes(b"same")
                    ctx = check_config.Context(repo / "app", stack_root=stack)
                    result = check_config.Result("registry")
                    check_config.check_repo_scripts(ctx, result)
                    self.assertFalse(result.failures)
                    self.assertIn("1 byte-identical", result.notes[0])
                    linked = source if shipped else copies
                    (linked / "rename.sh").unlink()
                    if directory:
                        linked.rmdir()
                        linked.symlink_to(external, target_is_directory=True)
                    else:
                        (linked / "rename.sh").symlink_to(external / "rename.sh")
                    result = check_config.Result("registry")
                    with mock.patch.object(Path, "read_bytes", side_effect=AssertionError("read a link")):
                        check_config.check_repo_scripts(ctx, result)
                    self.assertTrue(result.failures)

    def confirmation_fixture(self, root):
        app, stack = root / "app", root / "stack"
        (app / "product/compliance").mkdir(parents=True)
        (stack / "_blueprints").mkdir(parents=True)
        (stack / "_blueprints/DECISIONS.md").write_text(
            "| L-125 | x | x | x | confirm-later |\n| L-38 | x | x | x | deferred |\n"
            "| L-01 | x | x | x | decided |\n", encoding="utf-8")
        return app, stack

    def test_confirmation_markers_include_hidden_product_files_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            names = ("product/.meta.json", "product/notes.json", "product/compliance/.gitkeep",
                     "product/ordinary.md", "product/.DS_Store", "product/.hidden/notes.txt")
            marker = "confirm"
            for name in (*names, "product/_blueprints/notes.md", "product/DECISIONS.md", "config/notes.md"):
                path = app / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text('{"comment":"[' + marker + '] (L-38)"}', encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertCountEqual([line.split(":")[0] for line in failures], names)
            self.assertTrue(all("L-38, a deferred row" in line for line in failures))

    def test_ledger_and_markers_scan_product_and_template_text_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            (app / "product/DECISIONS.md").write_text("| P-id | Answer |\n|---|---|\n", encoding="utf-8")
            marker, unknown = "confirm", "L-" + "99999"
            expected = []
            for root, directory in ((app, "product"), (stack, "templates/product")):
                for name in (".gitkeep", ".meta.json", "notes.md"):
                    relative = f"{directory}/compliance/{name}"
                    path = root / relative
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(f"Policy per {unknown}\n[{marker}] (L-38)", encoding="utf-8")
                    expected.append(relative)
            for path in (app / "product/_blueprints/.gitkeep", stack / "examples/other/product/.meta.json"):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(f"Policy per {unknown}\n[{marker}] (L-38)", encoding="utf-8")
            ctx = check_config.Context(app, stack_root=stack)
            failures = check_config.check_ledger(ctx).failures
            self.assertCountEqual(failures, [
                f"product/: 3 citation(s) name {unknown}, which is a row of neither ledger",
                f"3 citation(s) under the stack name a row of neither ledger: {unknown} 3",
            ])
            failures = check_config.check_confirm_markers(ctx).failures
            self.assertCountEqual([line.split(":")[0] for line in failures], expected)
            self.assertTrue(all("L-38, a deferred row" in line for line in failures))

    def test_stack_readme_can_only_cite_stack_decisions(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            product_id = "P-" + "1"
            (app / "product/DECISIONS.md").write_text(
                f"| P-id | Answer |\n|---|---|\n| {product_id} | decision |\n", encoding="utf-8")
            readme = stack / "README.md"
            readme.write_text(f"See {product_id}.", encoding="utf-8")
            ctx = check_config.Context(app, stack_root=stack)
            failures = check_config.check_ledger(ctx).failures
            self.assertEqual(len(failures), 1, failures)
            self.assertIn("product-ledger row", failures[0])
            readme.write_text("See L-125.", encoding="utf-8")
            self.assertEqual(check_config.check_ledger(ctx).failures, [])

    def test_reusable_templates_only_cite_stack_rows(self):
        marker = "confirm"
        product, moved = "P-" + "1", "L-" + "77"
        for directory in ("templates/product", "templates/config"):
            for has_rows in (True, False):
                with self.subTest(directory=directory, has_rows=has_rows), tempfile.TemporaryDirectory() as tmp:
                    app, stack = self.confirmation_fixture(Path(tmp))
                    ledger = "".join(f"| {rid} | x | x | x | confirm-later |\n" for rid in (product, moved))
                    header = "| P-id | Original ids | Title | Owner | Status |\n|---|---|---|---|---|\n"
                    (app / "product/DECISIONS.md").write_text(
                        header + (ledger if has_rows else ""), encoding="utf-8")
                    template = stack / directory / "nested/notes.md"
                    template.parent.mkdir(parents=True)
                    text = f"Policy per {product}\n[{marker}] ({moved})\n[{marker}] {product}\n[{marker}] L-125"
                    template.write_text(text, encoding="utf-8")
                    if has_rows:
                        (app / "product/notes.md").write_text(text, encoding="utf-8")
                    ctx = check_config.Context(app, stack_root=stack)
                    failures = check_config.check_ledger(ctx).failures
                    self.assertEqual(len(failures), 1, failures)
                    self.assertIn("3 citation(s) under the stack", failures[0])
                    for rid in (product, moved):
                        self.assertIn(rid, failures[0])
                    failures = check_config.check_confirm_markers(ctx).failures
                    self.assertEqual([f.split(":")[:2] for f in failures],
                                     [[f"{directory}/nested/notes.md", n] for n in ("2", "3")])
                    template.write_text(f"[{marker}] (L-125)", encoding="utf-8")
                    self.assertEqual(check_config.check_ledger(ctx).failures, [])
                    self.assertEqual(check_config.check_confirm_markers(ctx).failures, [])

    def test_stack_ownership_uses_the_innermost_root(self):
        for layout in ("separate", "implicit", "explicit", "custom", "example"):
            with self.subTest(layout=layout), tempfile.TemporaryDirectory() as tmp:
                app, stack = self.confirmation_fixture(Path(tmp))
                if layout == "example":
                    (stack / "examples").mkdir()
                    app = app.rename(stack / "examples/demo")
                elif layout != "separate":
                    stack = stack.rename(app / ("vendor" if layout == "custom" else "stack"))
                registry = stack / check_config.REGISTRY_FILE
                registry.parent.mkdir(parents=True, exist_ok=True)
                registry.write_text('[targets.demo]\nstatus = "active"\n', encoding="utf-8")
                (stack / "demo").mkdir()
                (stack / "demo/source.md").touch()
                marker = "confirm"
                template = stack / "templates/product/notes.md"
                foreign = stack / "examples/other/product/notes.md"
                for path in (template, foreign, app / "product/notes.md"):
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(f"[{marker}] (L-38)", encoding="utf-8")
                ctx = check_config.Context(app, stack_root=None if layout == "implicit" else stack)
                self.assertEqual(ctx.rel(template), "templates/product/notes.md")
                self.assertTrue(ctx.generated["demo"])
                self.assertEqual(ctx.files.count(template), 1)
                failures = check_config.check_confirm_markers(ctx).failures
                self.assertCountEqual([line.split(":")[0] for line in failures],
                                      ["templates/product/notes.md", "product/notes.md"])
                self.assertTrue(all("L-38, a deferred row" in line for line in failures))

    def test_confirmation_compound_connectors_and_styled_identifiers(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            with (stack / "_blueprints/DECISIONS.md").open("a", encoding="utf-8") as ledger:
                ledger.write("| L-134 | x | x | x | confirm-later |\n")
            marker = "confirm"
            rows = ["L-125, L-134, & L-38", "L-125, L-134, and L-38", "L-125, L-134, or L-38",
                    "L-125 and L-38", "(L-125) or (L-38)", "(L-125) and/or (L-38)"]
            rows += [f"L-125 and {style}L-38{style}" for style in ("**", "*", "`")]
            rows += ["**L-125** and *L-134* and/or `L-38`", "**L-38** (see L-125)"]
            controls = ("**L-125** (see L-38)", "L-125, & *L-134*", "(L-125) and/or (L-134)")
            (app / "product/notes.md").write_text(
                "\n".join(f"[{marker}] {row}" for row in (*rows, *controls)), encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([(int(line.split(":")[1]), line.split("cites ")[1]) for line in failures],
                             [(line, "L-38, a deferred row") for line in range(1, len(rows) + 1)])

    def test_confirmation_connected_groups_and_identifiers(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            marker = "confirm"
            rows = [left + join + right for left in ("L-125", "(L-125)")
                    for join in (", ", "; ", " and ", " & ", "/", " + ", " or ")
                    for right in ("L-38", "(L-38)")]
            rows.extend(("(L-125) and L-125, (see (L-38))", "L-125, (L-125) & L-38",
                         f"(L-125) and (L-38) followed by [{marker}]"))
            controls = ("L-125 (see L-38)", "(L-125) followed by (L-38)", "(L-125) + L-125")
            (app / "product/notes.md").write_text(
                "\n".join(f"[{marker}] {row}" for row in (*rows, *controls)), encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([(int(line.split(":")[1]), line.split("cites ")[1]) for line in failures],
                             [(line, "L-38, a deferred row") for line in range(1, len(rows) + 1)] +
                             [(len(rows), "no ledger row")])

    def test_confirmation_markdown_preserves_direct_citations(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            marker = "confirm"
            rows = [f"{style}[{marker}]{style} {cite}" for style in ("", "**", "__", "*", "_", "`")
                    for cite in ("L-125", "(L-125)", "L-38 (see L-125)")]
            (app / "product/.meta.json").write_text("\n".join(rows), encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([(int(line.split(":")[1]), line.split("cites ")[1]) for line in failures],
                             [(line, "L-38, a deferred row") for line in range(3, len(rows) + 1, 3)])

    def test_confirmation_lists_with_markdown_links_and_nested_styles(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            marker = "confirm"
            rows = ("L-125 and **`L-38`**", "L-125 and ***L-38***",
                    "L-125 and [L-38](../stack/_blueprints/DECISIONS.md)", "(L-125) and / or (L-38)",
                    "_**L-125**_ and/or [**L-38**](url)", "[L-125](url), & __`L-38`__",
                    "**[L-125](docs/(notes))** and L-38", "L-125, and / or L-38")
            controls = ("[L-125](docs/L-38)", "***L-125*** (see L-38)", "L-125 and **`L-125`**")
            (app / "product/notes.md").write_text(
                "\n".join(f"[{marker}] {row}" for row in (*rows, *controls)), encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([(int(line.split(":")[1]), line.split("cites ")[1]) for line in failures],
                             [(line, "L-38, a deferred row") for line in range(1, len(rows) + 1)])

    def test_confirmation_reference_links_and_decorated_connectors(self):
        marker = "confirm"
        for link in ("[L-125][pins]", "[L-125][]", "[L-125]", "[L-125](docs/(pins))",
                     "**[L-125][pins]**", "[**L-125**][pins]", "L-125"):
            for join in ("and", "**and**", "*and*", "_and_", "`and`", "**,**", ", _and_", "**&**", "or"):
                with self.subTest(link=link, join=join):
                    line = f"[{marker}] {link} {join} [L-38][]"
                    match = check_config.CONFIRM_MARKER.search(line)
                    self.assertEqual(check_config.marker_citations(line, match), ["L-125", "L-38"])
        for text in ("[L-125][L-38]", "[L-125](docs/L-38)", "[L-125] and see L-38",
                     "[L-125][] (see L-38)", "[L-125][pins] **and** later (L-38)"):
            line = f"[{marker}] {text}"
            self.assertEqual(check_config.marker_citations(line, check_config.CONFIRM_MARKER.search(line)), ["L-125"])

    def test_confirmation_link_escapes_titles_and_styled_compound_connectors(self):
        marker = "confirm"
        for link in ("L-125", r"[L-125](docs/\(pins)", r"[L-125](docs/\)pins)",
                     '[L-125](docs/pins "Version (draft")', "[L-125](url 'L-99 )')",
                     r'[L-125](docs/(pins) "title \" (L-99")', "[L-125](<docs/(pins>)"):
            for join in ("and", "**and** / **or**", "_and_ **/** `or`", "**and/or**", ", *and*/*or*"):
                with self.subTest(link=link, join=join):
                    line = f"[{marker}] {link} {join} L-38"
                    match = check_config.CONFIRM_MARKER.search(line)
                    self.assertEqual(check_config.marker_citations(line, match), ["L-125", "L-38"])
                    self.assertEqual(check_config.marker_citations(line.replace(join + " L-38", "see L-38"), match),
                                     ["L-125"])

    def test_confirmation_groups_use_only_visible_link_text(self):
        marker = "confirm"
        for link in (r"[L-38](docs/\(pins)", '[L-38](docs "Version (draft")',
                     r"[L-38](docs/(pins) 'a )')", "[L-38][pins]", "[L-38][]", "[L-38]"):
            for group in (f"({link})", f"(see ({link}))", f"([L-125](url) **and** / **or** {link})"):
                with self.subTest(group=group):
                    line = f"[{marker}] L-125 and {group}"
                    self.assertEqual(check_config.marker_citations(line, check_config.CONFIRM_MARKER.search(line)),
                                     ["L-125", "L-38"])
        for link in ("[L-125](docs/L-38)", "[L-125][L-38]", '[L-125](docs "L-38")'):
            for line in (f"[{marker}] ({link})", f"{link} [{marker}]"):
                self.assertEqual(check_config.marker_citations(line, check_config.CONFIRM_MARKER.search(line)),
                                 ["L-125"])

    def test_confirmation_nested_groups_and_direct_lists(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            marker = "confirm"
            rows = ("(L-38 (see L-125))", "(L-38; related decision (L-125))",
                    "L-125 and L-38", "(L-125 and L-38)", "L-125, L-38",
                    "L-125, L-125, and L-38", "(L-125 (see L-38))",
                    "Python (minor) (L-125)", "(L-125 (see L-125))", "L-125 and L-125")
            (app / "product/notes.md").write_text(
                "\n".join(f"[{marker}] {row}" for row in rows), encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([(int(line.split(":")[1]), line.split("cites ")[1]) for line in failures],
                             [(line, "L-38, a deferred row") for line in range(1, 8)])

    def test_preceding_citation_distance_ignores_link_destinations(self):
        marker = "confirm"
        for destination in ("(x)", "(docs/" + "x" * 60 + "/L-38)", "[" + "x" * 60 + "]"):
            for gap, expected in ((" ", ["L-125"]), (" unrelated" * 6, [])):
                with self.subTest(destination=destination, gap=gap):
                    line = f"[L-125]{destination}{gap}[{marker}]"
                    match = check_config.CONFIRM_MARKER.search(line)
                    self.assertEqual(check_config.marker_citations(line, match), expected)

    def test_confirmation_preceding_lists_keep_every_visible_row(self):
        marker = "confirm"
        for prefix in ("(L-38, L-125)", "(L-38 and L-125)", "L-38, L-125",
                       "(L-38) and/or **L-125**", "(see L-38 (and L-125))",
                       "(L-38, L-125, L-38)", "(L-38 and [L-125](docs/L-01)",
                       "(L-38, [L-125](docs/" + "x" * 60 + "))"):
            with self.subTest(prefix=prefix):
                line = f"{prefix} [{marker}]"
                match = check_config.CONFIRM_MARKER.search(line)
                self.assertEqual(check_config.marker_citations(line, match), ["L-38", "L-125"])
        for prefix in ("(L-38) unrelated (L-125)", "[L-125](docs/L-38)",
                       f"[{marker}] (L-38) then L-125", "L-38 (L-125)"):
            line = f"{prefix} [{marker}]"
            match = list(check_config.CONFIRM_MARKER.finditer(line))[-1]
            self.assertEqual(check_config.marker_citations(line, match), ["L-125"])

    def test_confirmation_inside_a_preceding_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            marker = "confirm"
            rows = (f"L-125 (L-38 [{marker}])", f"(L-125 [{marker}])",
                    f"L-125 (see ([L-38](docs/L-125) [{marker}]))",
                    f"([L-125][L-38] [{marker}])", f"([text](docs/L-125) [{marker}])")
            (app / "product/notes.md").write_text("\n".join(rows), encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([(int(line.split(":")[1]), line.split("cites ")[1]) for line in failures],
                             [(1, "L-38, a deferred row"), (3, "L-38, a deferred row"), (5, "no ledger row")])

    def test_confirmation_citations_belong_to_one_marker(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = self.confirmation_fixture(Path(tmp))
            marker = "confirm"
            rows = (
                f"[{marker}] L-125, L-38",
                f"[{marker}] L-125, L-01",
                f"[{marker}] (L-125, L-38)",
                f"[{marker}] (L-125) followed by [{marker}]",
                f"[{marker}] missing [{marker}] (L-125)",
                f"[{marker}] Python (minor) (L-125)",
                f"[{marker}] L-125 followed by [{marker}]",
                f"[{marker}] L-125, L-38, L-01, L-38",
                f"L-125 [{marker}]",
                f"[{marker}] L-125, L-125",
                f"[{marker}] (L-125) and [{marker}] (L-125)",
            )
            (app / "product/notes.md").write_text("\n".join(rows), encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([(int(line.split(":")[1]), line.split("cites ")[1]) for line in failures], [
                (1, "L-38, a deferred row"), (2, "L-01, a decided row"), (3, "L-38, a deferred row"),
                (4, "no ledger row"), (5, "no ledger row"), (7, "no ledger row"),
                (8, "L-38, a deferred row"), (8, "L-01, a decided row"),
            ])

    def test_confirm_markers_require_explicit_open_status_and_accept_descriptions(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "product").mkdir(parents=True)
            stack.mkdir()
            marker = "confirm"
            ledger = app / "product/DECISIONS.md"
            states = ("confirm-later", "deferred", "decided", "", "confirm-later-invalid")
            rows = {f"P-{i}": state for i, state in enumerate(states, 1)}
            ledger.write_text("".join(f"| {rid} | x | x | x | {state} |\n"
                                      for rid, state in rows.items()), encoding="utf-8")
            later, deferred = list(rows)[:2]
            sample = app / "product/extra.toml"
            sample.write_text("".join(f"# [{marker}] Python version ({rid})\n" for rid in rows) +
                              f"# [{marker}] ({later}, {deferred})\n# [{marker}] missing [{marker}] ({later})\n",
                              encoding="utf-8")
            failures = check_config.check_confirm_markers(check_config.Context(app, stack_root=stack)).failures
            self.assertEqual([line.split(":")[1] for line in failures], ["2", "3", "4", "5", "6", "7"])
            self.assertIn("cites no ledger row", failures[-1])

    def test_fill_markers_scan_internal_file_links_and_refuse_unwalked_links(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app, stack = self.fill_marker_fixture(root)
            drafts = app / "drafts"
            drafts.mkdir()
            (drafts / "extra.md").write_text("[fill] unanswered", encoding="utf-8")
            (root / "outside.md").write_text("[fill] external content", encoding="utf-8")
            (drafts / "external.md").symlink_to("../../outside.md")
            (app / "product/additional").symlink_to("../drafts", target_is_directory=True)
            (app / "product/compliance/extra.md").symlink_to("../../drafts/extra.md")
            (app / "config/loop").symlink_to("loop")
            ctx = check_config.Context(app, stack_root=stack)
            failures = check_config.check_fill_markers(ctx).failures
            self.assertEqual([line.split(":")[0] for line in failures],
                             ["config/loop", "product/additional", "product/compliance/extra.md"])
            self.assertIn(":1: [fill] left: [fill] unanswered", failures[-1])
            self.assertNotIn("external content", "\n".join(failures))

    def test_fill_markers_reports_unlisted_escaping_links_without_reading_them(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app, stack = self.fill_marker_fixture(root)
            outside = root / "outside"
            outside.mkdir()
            secret = outside / "secret.md"
            secret.write_text("[fill] external content", encoding="utf-8")
            (app / "product/compliance/extra.md").symlink_to(secret)
            (app / "product/additional").symlink_to(outside, target_is_directory=True)
            (app / "config/extra.md").symlink_to(secret)
            (app / "config/internal.toml").symlink_to("project.toml")
            ctx = check_config.Context(app, stack_root=stack)
            with mock.patch.object(check_config, "read_text", wraps=check_config.read_text) as read:
                failures = check_config.check_fill_markers(ctx).failures
            self.assertNotIn(secret, [call.args[0].resolve() for call in read.call_args_list])
            self.assertEqual([line.split(":")[0] for line in failures],
                             ["config/extra.md", "product/additional", "product/compliance/extra.md"])
            self.assertTrue(all("leaves the app root" in line for line in failures))

    def test_external_ledger_never_reaches_any_reader(self):
        for linked_parent in (True, False):
            with self.subTest(linked_parent=linked_parent), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                app, stack, outside = root / "app", root / "stack", root / "external"
                for folder in (app, stack, outside):
                    folder.mkdir()
                ledger = outside / "DECISIONS.md"
                # Only the temporary stack should contain a live marker and citation.
                row_id, marker = "S-" + "909", "confirm"
                ledger.write_text(f"| {row_id} | x | x | x | confirm-later |\n", encoding="utf-8")
                if linked_parent:
                    (app / "product").symlink_to(outside, target_is_directory=True)
                else:
                    (app / "product").mkdir()
                    (app / "product/DECISIONS.md").symlink_to(ledger)
                (stack / "sample.md").write_text(f"[{marker}] {row_id}\n", encoding="utf-8")
                ctx = check_config.Context(app, stack_root=stack)
                with mock.patch.object(check_config, "read_text", wraps=check_config.read_text) as read:
                    self.assertNotIn(row_id, check_config.known_citations(ctx)[0])
                    failures = check_config.check_ledger(ctx).failures
                    self.assertTrue(any("product/DECISIONS.md: missing" in line for line in failures))
                    failures = check_config.check_confirm_markers(ctx).failures
                    self.assertTrue(any(f"{row_id}, which is not a row" in line for line in failures), failures)
                    self.assertNotIn(ledger, [call.args[0].resolve() for call in read.call_args_list])

    def test_vocabulary_captures_are_private_to_each_expression(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app, stack = root / "app", root / "stack"
            (app / "product").mkdir(parents=True)
            stack.mkdir()
            (stack / "ZebraZebra.md").write_text(
                "Zebra Zebra\nZebra ZebraX\nLion Lion\nTiger Tiger\n", encoding="utf-8")
            ctx = check_config.Context(app, stack_root=stack)
            for prefix in ([], ["Haystack"], [r"(?P<p0>Other) (?P=p0)"]):
                with self.subTest(prefix=prefix):
                    ctx.toml[ctx.path(check_config.VOCABULARY_FILE)] = {
                        "words": {"list": []}, "patterns": {"list": [r"(Lion) \1"]},
                        "phrases": {"hard": prefix + [r"(Zebra) \1"], "weak": [r"(?i)(Tiger) \1"]},
                    }
                    result = check_config.check_product_words(ctx)
                    self.assertEqual(len(result.failures), 3, result.failures)
                    self.assertIn('file name: "Zebra Zebra"', result.failures[0])
                    self.assertIn(':1: "Zebra Zebra"', result.failures[1])
                    self.assertIn(':3: "Lion Lion"', result.failures[2])
                    self.assertTrue(any("weak phrases: 1 hit" in note for note in result.notes))

    def test_verbose_global_flags_preserve_word_boundaries_and_captures(self):
        for pattern in (r"(?x) (?i) (Zebra) \s \1", "(?x) # comment\n (?i) (Zebra) \\s \\1 # end",
                        r"(?#about)(?i)(Zebra) \s*\1", r"(?#escaped\) comment)(?i)(Zebra) \1"):
            with self.subTest(pattern=pattern):
                regex = check_config.whole_word_regex(pattern)
                self.assertEqual(regex.fullmatch("Zebra zebra").groups(), ("Zebra",))
                self.assertIsNone(regex.search("Zebra ZebraX"))

    def test_examples_reject_contract_inventory_drift(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack = Path(tmp) / "stack"
            app = stack / "examples/sample"
            shutil.copytree(scripts_dir.parent / "examples/library", app)
            ctx = check_config.Context(Path(tmp), stack_root=stack, app_root=Path(tmp) / "external")
            with mock.patch.object(check_config, "CHECKS", (check_config.check_data_refs,)):
                self.assertEqual(check_config.check_examples(ctx).failures, [])
                for file, before, after, key in (
                    ("kotlin-app-modules", "LoanSurface", "LoanApi", "LoanApi"),
                    ("kotlin-sdk-kernel", '"FineId", ', "", "kernel.identifiers"),
                    ("kotlin-sdk-kernel", "value_names = \"LoanId, ", "value_names = \"", "kernel.value_names"),
                    ("vocabularies", '"desk_item_id.rs", ', "", "vocabulary.value_objects.files"),
                ):
                    with self.subTest(key=key):
                        path = app / "product/contracts" / (file + ".toml")
                        original = path.read_text(encoding="utf-8")
                        path.write_text(original.replace(before, after), encoding="utf-8")
                        failures = check_config.check_examples(ctx).failures
                        path.write_text(original, encoding="utf-8")
                        self.assertEqual(len(failures), 1, failures)
                        self.assertIn("sample: data-refs:", failures[0])
                        self.assertIn(key, failures[0])

    def copied_library(self, tmp):
        stack = Path(check_config.__file__).resolve().parent.parent
        app = Path(tmp) / "app"
        shutil.copytree(stack / "examples/library", app)
        return stack, app

    def test_phase_1_module_rejects_deferred_features_even_alongside_current_ones(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack, app = self.copied_library(tmp)
            ctx = check_config.Context(app, app_root=app, stack_root=stack)
            scope = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]
            scope["features"].append({"id": "LF-04", "phase": 2, "owners": {"backend": "laterbox"}})
            scope["phases"]["phase_2"].append("LF-04")
            module = {"name": "laterbox", "target": "rust-backend", "phase": 1, "layers": ["domain"]}
            ctx.toml[ctx.path(check_config.MANIFEST_FILE)]["modules"].append(module)
            for features in (["LF-04"], ["LF-01", "LF-04"]):
                with self.subTest(features=features):
                    module["features"] = features
                    failures = check_config.check_manifest(ctx).failures
                    self.assertEqual(len(failures), 1, failures)
                    self.assertIn("laterbox", failures[0])
                    self.assertIn("phase-1 module references phase-2 feature 'LF-04'", failures[0])

            module.update(phase=2, features=["LF-04"])
            self.assertEqual(check_config.check_manifest(ctx).failures, [])

    def test_phase_1_feature_list_and_split_features(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack, app = self.copied_library(tmp)
            ctx = check_config.Context(app, app_root=app, stack_root=stack)
            scope = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]
            feature = {"id": "LF-04", "owners": {"backend": "holdings"}}
            scope["features"].append(feature)
            scope["phases"].pop("phase_2", None)
            modules = ctx.toml[ctx.path(check_config.MANIFEST_FILE)]["modules"]
            modules[0]["features"].append("LF-04")

            # The required phase_1 list still applies without optional phase details.
            failures = check_config.check_manifest(ctx).failures
            self.assertEqual(len(failures), 1, failures)
            self.assertIn("phase-2 feature 'LF-04'", failures[0])
            scope["phases"]["phase_1"].append("LF-04")
            self.assertEqual(check_config.check_manifest(ctx).failures, [])

            scope["phases"]["phase_2"] = ["LF-04"]
            failures = check_config.check_manifest(ctx).failures
            self.assertTrue(any("phase-2 feature 'LF-04'" in line for line in failures), failures)
            scope["phases"]["split"] = ["LF-04"]
            self.assertEqual(check_config.check_manifest(ctx).failures, [])

            feature["phase"] = 2
            failures = check_config.check_manifest(ctx).failures
            self.assertTrue(any("phase-2 feature 'LF-04'" in line for line in failures), failures)

    def test_phase_2_module_does_not_cover_a_phase_1_feature(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack, app = self.copied_library(tmp)
            manifest = app / "product/product.toml"
            text = manifest.read_text(encoding="utf-8").replace(', "LF-03"', "")
            text += ('\n[[modules]]\nname = "laterbox"\ntarget = "rust-backend"\nphase = 2\n'
                     'features = ["LF-03"]\n'
                     'layers = ["domain", "application", "infrastructure", "presentation"]\n')
            manifest.write_text(text, encoding="utf-8")
            ctx = check_config.Context(app, app_root=app, stack_root=stack)
            result = check_config.check_manifest(ctx)
        self.assertIn("product/product.toml: phase-1 feature LF-03 has no module",
                      result.failures)
        self.assertNotIn("product/product.toml: phase-1 feature LF-01 has no module",
                         result.failures)
        self.assertNotIn("product/product.toml: phase-1 feature LF-02 has no module",
                         result.failures)

    def test_optional_phase_lists_must_contain_only_feature_ids(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack, app = self.copied_library(tmp)
            ctx = check_config.Context(app, app_root=app, stack_root=stack)
            phases = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]["phases"]
            for key in ("phase_2", "split"):
                phases[key] = ["LF-999"]
                failures = check_config.check_manifest(ctx).failures
                self.assertTrue(any(f"[phases] {key} names unknown feature id 'LF-999'" in f
                                    for f in failures), failures)
                for value in (["LF-01", 2], [False], "LF-01"):
                    with self.subTest(key=key, value=value):
                        phases[key] = value
                        failures = check_config.check_manifest(ctx).failures
                        self.assertTrue(any(f"[phases] {key} is not a list" in f for f in failures), failures)
                del phases[key]
            self.assertEqual(check_config.check_manifest(ctx).failures, [])

    def test_explicit_phase_1_feature_needs_both_listing_and_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack, app = self.copied_library(tmp)
            ctx = check_config.Context(app, app_root=app, stack_root=stack)
            scope = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]
            scope["features"].append({"id": "LF-04", "phase": 1})
            unlisted = f"{check_config.FEATURE_SCOPE_FILE}: phase-1 feature LF-04 is missing from [phases] phase_1"
            uncovered = "product/product.toml: phase-1 feature LF-04 has no module"
            self.assertCountEqual(check_config.check_manifest(ctx).failures, [unlisted, uncovered])
            scope["features"][-1]["owners"] = {"backend": "holdings"}
            ctx.toml[ctx.path(check_config.MANIFEST_FILE)]["modules"][0]["features"].append("LF-04")
            self.assertEqual(check_config.check_manifest(ctx).failures, [unlisted])
            scope["phases"]["phase_1"].append("LF-04")
            self.assertEqual(check_config.check_manifest(ctx).failures, [])

    def test_todo_reports_a_non_string_role_instead_of_raising(self):
        with tempfile.TemporaryDirectory() as tmp:
            stack, app = self.copied_library(tmp)
            manifest = app / "product/product.toml"
            text = manifest.read_text(encoding="utf-8").replace(
                'roles = ["permission-module"]',
                'roles = [{ name = "permission-module" }]')
            manifest.write_text(text, encoding="utf-8")
            output = io.StringIO()
            with mock.patch.object(check_config, "CHECKS", (check_config.check_manifest,)), \
                    redirect_stdout(output):
                status = check_config.main(
                    ["--stack-root", str(stack), "--app-root", str(app), "--todo"])
        lines = output.getvalue().splitlines()
        self.assertEqual(status, 1)
        self.assertTrue(any("role {" in line and "is not one of" in line for line in lines),
                        lines)
        self.assertIn("todo: no fill left; 0 of 1 checks passed (failed: manifest)", lines)


class TodoReportTests(unittest.TestCase):
    def test_nested_samples_never_suggest_deleting_the_outer_block(self):
        lines = ["# [sample target=unused]", "# [sample target=active]", "[[modules]]",
                 "# [end sample]", "# [end sample]", "# [sample target=ok]", "# [end sample]"]
        self.assertEqual(check_config.sample_blocks(lines), [("ok", 6, 7)])

    def test_todo_reports_invalid_ipv6_url_and_still_checks_the_other_host(self):
        source = Path(check_config.__file__).resolve().parent.parent
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            stack = Path(tmp) / "stack"
            shutil.copytree(source / "examples/library", app)
            for path in (check_config.ONBOARDING_FILE, check_config.REGISTRY_FILE):
                (stack / path).parent.mkdir(parents=True)
                shutil.copy(source / path, stack / path)
            (app / "config/project.toml").write_text(
                '[project]\nbase_url_production = "https://[2001:db8::1"\n'
                'base_url_staging = "https://[::1]:8080"\n', encoding="utf-8")
            (stack / "README.md").write_text("https://[::1]:8080\n", encoding="utf-8")
            output = io.StringIO()
            with mock.patch.object(check_config, "CHECKS", (check_config.check_literal_names,)), \
                    redirect_stdout(output):
                status = check_config.main(["--stack-root", str(stack), "--app-root", str(app), "--todo"])
        lines = output.getvalue().splitlines()
        self.assertEqual(status, 1)
        error = "  literal-names: config/project.toml: [project] base_url_production is not a valid URL"
        self.assertIn(error, lines)
        self.assertTrue(lines[lines.index(error) - 1].startswith("step "), lines)
        self.assertNotIn("2001:db8", output.getvalue())
        self.assertTrue(any("base_url_staging host" in line for line in lines), lines)

    def test_todo_names_checks_as_the_report_does(self):
        stack = Path(check_config.__file__).resolve().parent.parent
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            shutil.copytree(stack / "examples/library", app)
            with (app / "config/mode.toml").open("a", encoding="utf-8") as handle:
                handle.write('\nbroken = = "x"\n')
            # Two checks keep the run short; the summary names come from their results.
            checks = (check_config.check_toml_parse, check_config.check_fill_markers)
            output = io.StringIO()
            with mock.patch.object(check_config, "CHECKS", checks), redirect_stdout(output):
                status = check_config.main(["--stack-root", str(stack), "--app-root", str(app), "--todo"])
        lines = output.getvalue().splitlines()
        self.assertEqual(status, 1)
        self.assertIn("todo: no fill left; 1 of 2 checks passed (failed: toml-parse)", lines)
        self.assertTrue(any(line.startswith("  toml-parse: config/mode.toml: ") for line in lines), lines)

    def test_todo_maps_only_app_paths_to_steps(self):
        for message, expected in (
            ("config/project.toml: broken", "config/project.toml"),
            ("rust-sdk/design-rules/a.toml: needs product/contracts/kotlin-app-modules.toml",
             "product/contracts/kotlin-app-modules.toml"),
            ("examples/library/config/project.toml: broken", None),
            ("templates/product/contracts/kotlin-app-modules.toml: broken", None),
        ):
            with self.subTest(message=message):
                self.assertEqual(check_config.failure_app_file(message), expected)

        def stack_and_app_files(ctx):
            result = check_config.Result("stack-and-app")
            result.failures.extend(("examples/library/config/project.toml: stack example",
                                    "templates/product/contracts/kotlin-app-modules.toml: stack template",
                                    "config/project.toml: app file"))
            return result

        stack = Path(check_config.__file__).resolve().parent.parent
        output = io.StringIO()
        with mock.patch.object(check_config, "CHECKS", (stack_and_app_files,)), redirect_stdout(output):
            status = check_config.main(["--stack-root", str(stack), "--app-root", str(stack / "examples/library"),
                                        "--todo"])
        lines = output.getvalue().splitlines()
        self.assertEqual(status, 1)
        other = lines.index("other checks:")
        self.assertEqual(lines[other + 1:], ["  stack-and-app: examples/library/config/project.toml: stack example",
                                             "  stack-and-app: templates/product/contracts/kotlin-app-modules.toml: "
                                             "stack template",
                                             "todo: no fill left; 0 of 1 checks passed (failed: stack-and-app)"])
        app = lines.index("  stack-and-app: config/project.toml: app file")
        self.assertTrue(lines[app - 1].startswith("step "), lines)


class StrictToml10Tests(unittest.TestCase):
    def test_inline_table_allows_a_multiline_array_value(self):
        # TOML 1.0 allows an array to span lines, so an array value inside an
        # inline table may too (Python 3.14's and 3.15's tomllib both accept it).
        for text in ("a = { b = [\n  1,\n  2,\n] }\n", "a = { b = [\n] }\n",
                     "a = { b = [1, 2,] }\n"):
            with self.subTest(text=text):
                self.assertEqual(check_config.strict_toml10_findings(text), [])
        # A newline at the inline table's own bracket depth is still a 1.1
        # construct, and so is one inside an inline table nested in an array.
        for text in ("a = { b = 1,\n c = 2 }\n", "a = [ { b = 1,\n c = 2 } ]\n",
                     "a = { b = [\n  1,\n],\n c = 2 }\n"):
            with self.subTest(text=text):
                self.assertEqual(check_config.strict_toml10_findings(text),
                                 [(1, check_config.TOML10_NEWLINE)])
        # A trailing comma belongs to the inline table, not to its array value.
        self.assertEqual(check_config.strict_toml10_findings("a = { b = [\n  1,\n], }\n"),
                         [(3, check_config.TOML10_TRAILING)])


class DeclRegressionGuardTests(unittest.TestCase):
    def _scan_one(self, lang, target, code, extra_targets=None):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target_rows = [
                f'[targets.{target}]\nstatus = "active"\nlanguages = ["{lang}"]\nroots = ["src/"]\n'
            ]
            edges_lines = []
            for extra, (status, extra_lang) in (extra_targets or {}).items():
                target_rows.append(
                    f'[targets.{extra}]\nstatus = "{status}"\nlanguages = ["{extra_lang}"]\nroots = ["{extra}/"]\n'
                )
            if extra_targets:
                deps = ", ".join(f'"{k}"' for k in extra_targets)
                edges_lines.append(f'{target} = [{deps}]')
            (root / "_cross_target/folder-structures").mkdir(parents=True)
            (root / "_cross_target/folder-structures/repo.toml").write_text(
                "\n".join(target_rows), encoding="utf-8"
            )
            (root / "_cross_target/design-rules/organization").mkdir(parents=True)
            (root / "_cross_target/design-rules/organization/target-dependencies.toml").write_text(
                "[dependency_flow.edges]\n" + "\n".join(edges_lines) + "\n", encoding="utf-8"
            )
            (root / check_config.DECLARATIONS_ALLOW_FILE).parent.mkdir(parents=True, exist_ok=True)
            (root / check_config.DECLARATIONS_ALLOW_FILE).write_text("", encoding="utf-8")
            p = root / target / "code-structures" / lang / "sample.toml"
            p.parent.mkdir(parents=True)
            p.write_text(f'output_example = """\n{code}\n"""\n', encoding="utf-8")
            return check_config._decl_scan(check_config.Context(root, stack_root=root))

    def test_comparison_in_class_body_does_not_hide_later_members(self):
        kt = """interface Reader { fun read(): Int }
class Gauge(val level: Int) : Reader {
    private val isLow = level < 10
    fun check(): Boolean { return level > 0 }
    override fun read() = level
}
fun use(g: Gauge) { g.check(); g.read() }"""
        findings, _ = self._scan_one("kotlin", "kotlin-app", kt)
        self.assertEqual([f for f in findings if f["kind"] in ("K2", "K3")], [])

        ts = """interface Resettable { read(): number; reset(): void }
class Counter implements Resettable {
    ok = a < b
    read() { return x > 1 ? 1 : 2 }
    reset() {}
}"""
        findings, _ = self._scan_one("typescript", "react-web", ts)
        self.assertEqual([f for f in findings if f["kind"] == "K2"], [])

    def test_typescript_callable_property_aliases_and_accessor_satisfy_interface(self):
        ts = """type ReadFn = () => string
interface Fn { (): string }
interface Handler<T> { (value: T): void }
interface Spec {
    read: ReadFn
    onChange: Handler<string>
    invoke: Fn
    lazy: (x: number)
        => number
    size: number
}
class Impl implements Spec {
    accessor size = 1
    read() { return "ok" }
    onChange(value: string) {}
    invoke() { return "ok" }
    lazy(x: number) { return x }
}"""
        findings, _ = self._scan_one("typescript", "react-web", ts)
        self.assertEqual([f for f in findings if f["kind"] == "K2"], [])

    def test_swift_observed_properties_stay_in_memberwise_init(self):
        sw = """struct BoxA {
    var size: Int {
        didSet { }
    }
    var other: Int
}
struct BoxB {
    var size: Int { willSet { } }
    var other: Int
}
let a = BoxA(size: 2, other: 4)
let b = BoxB(size: 2, other: 4)"""
        findings, _ = self._scan_one("swift", "swift-app", sw)
        self.assertEqual([f for f in findings if f["kind"] == "K3"], [])

    def test_kotlin_member_call_with_later_dependency_target_does_not_crash(self):
        kt = """class Box(val value: Int) {
    fun size(): Int = value
}
fun use(b: Box) { b.size() }"""
        findings, _ = self._scan_one(
            "kotlin", "kotlin-app", kt, extra_targets={"graphics": ("later", "kotlin")}
        )
        self.assertEqual([f for f in findings if f["kind"] == "K3"], [])

    def test_multiline_and_object_generics_do_not_split_members(self):
        ts = """interface Handler<T> { (value: T): void }
interface Result<T> { ok: boolean; value: T }
interface Service {
    cache: Record<string, Array<{ id: string }>>
    handlers: Map<{ id: string }, Handler<string>>
    load(): Promise<
        ReadonlyArray<
            Result<{ id: string }>
        >
    >
    pick<
        K extends string,
    >(key: K): string
}
class Impl implements Service {
    cache = new Map()
    handlers = new Map()
    async load() { return [] }
    pick<
        K extends string,
    >(key: K) { return key }
}"""
        findings, _ = self._scan_one("typescript", "react-web", ts)
        self.assertEqual([f for f in findings if f["kind"] == "K2"], [])

        kt = """interface Reader {
    fun read(): Map<
        String,
        Int
    > = emptyMap()
}
class Impl : Reader"""
        findings, _ = self._scan_one("kotlin", "kotlin-app", kt)
        self.assertEqual([f for f in findings if f["kind"] == "K2"], [])

    def test_comparison_before_parenthesized_or_bracketed_gt_does_not_swallow_members(self):
        compose_kt = """interface Validatable { val isValid: Boolean }
class StateHolder(val score: Int) : Validatable {
    val isLow = score < 10
    override var isValid by mutableStateOf(score > 0)
}"""
        findings, _ = self._scan_one("kotlin", "kotlin-app", compose_kt)
        self.assertEqual([f for f in findings if f["kind"] == "K2"], [])

        param_kt = """class Box(
    val ok: Boolean = LIMIT < 10,
    val size: Int,
    @Check(1 > 0) val other: Int
)
val b = Box(ok = true, size = 1, other = 2)"""
        findings, _ = self._scan_one("kotlin", "kotlin-app", param_kt)
        self.assertEqual([f for f in findings if f["kind"] == "K3"], [])

        decorator_ts = """interface Form { read(): number; reset(): void }
class FormImpl implements Form {
    ok = LIMIT < 10
    @Check((v: number) => v > 0)
    read() { return 1 }
    reset() {}
}"""
        findings, _ = self._scan_one("typescript", "react-web", decorator_ts)
        self.assertEqual([f for f in findings if f["kind"] == "K2"], [])


if __name__ == "__main__":
    unittest.main()
