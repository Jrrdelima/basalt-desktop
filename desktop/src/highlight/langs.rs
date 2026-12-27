//! What tells the languages apart: their comments, quotes and words.

/// How a language is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Code,
    Shell,
    /// Keys and values, one a line.
    Data,
    Json,
    Css,
    Markup,
    Markdown,
}

pub struct Quote {
    pub open: &'static str,
    pub close: &'static str,
    /// A backslash takes the next character with it.
    pub escapes: bool,
    /// It may go on over the end of a line.
    pub lines: bool,
}
const fn quote(open: &'static str, escapes: bool, lines: bool) -> Quote {
    Quote { open, close: open, escapes, lines }
}

const DOUBLE: Quote = quote("\"", true, false);
const SINGLE: Quote = quote("'", true, false);
const BACK: Quote = quote("`", true, true);
const PLAIN: &[Quote] = &[DOUBLE, SINGLE];
const TRIPLE: &[Quote] = &[quote("\"\"\"", true, true), quote("'''", true, true), DOUBLE, SINGLE];
const OPEN_ENDED: &[Quote] = &[quote("\"", true, true), quote("'", true, true)];

pub struct Lang {
    /// The labels of code blocks and the endings of files it goes by.
    pub names: &'static str,
    pub kind: Kind,
    pub line: &'static [&'static str],
    pub block: Option<(&'static str, &'static str)>,
    pub quotes: &'static [Quote],
    pub keywords: &'static str,
    pub types: &'static str,
    /// Names with a capital and small letters are types.
    pub capitals: bool,
    pub any_case: bool,
}

const CODE: Lang = Lang {
    names: "",
    kind: Kind::Code,
    line: &["//"],
    block: Some(("/*", "*/")),
    quotes: PLAIN,
    keywords: "",
    types: "",
    capitals: true,
    any_case: false,
};
const SCRIPT: Lang = Lang { line: &["#"], block: None, ..CODE };

const C_TYPES: &str = "auto bool char char16_t char32_t double float half int int8_t int16_t int32_t int64_t long \
    ptrdiff_t short signed size_t ssize_t uint uint8_t uint16_t uint32_t uint64_t uintptr_t unsigned void wchar_t";
const SCRIPT_TYPES: &str = "any bigint boolean never number object string symbol unknown void";

pub const LANGS: &[Lang] = &[
    Lang {
        names: "rust rs",
        keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop \
            match mod move mut pub ref return self static struct super trait true type union unsafe use where while",
        types: "Self bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize",
        ..CODE
    },
    Lang {
        names: "cpp c++ cc cxx hpp hh h c cuda cu cl metal glsl hlsl vert frag comp",
        keywords: "alignas alignof asm break case catch class co_await co_return co_yield concept const consteval \
            constexpr constinit continue decltype default delete do else enum explicit export extern false final for \
            friend goto if import inline kernel module mutable namespace new noexcept nullptr operator override private \
            protected public register requires restrict return sizeof static static_assert static_cast struct switch \
            template this thread_local throw true try typedef typeid typename union uniform using virtual volatile \
            while NULL __device__ __global__ __host__ __shared__",
        types: C_TYPES,
        capitals: false,
        ..CODE
    },
    Lang {
        names: "javascript js mjs cjs jsx typescript ts mts cts tsx",
        quotes: &[DOUBLE, SINGLE, BACK],
        keywords: "abstract as async await break case catch class const continue debugger declare default delete do \
            else enum export extends false finally for from function get if implements import in infer instanceof \
            interface is keyof let namespace new null of override private protected public readonly return satisfies \
            set static super switch this throw true try type typeof undefined var while with yield",
        types: SCRIPT_TYPES,
        ..CODE
    },
    Lang {
        names: "python py pyi gyp",
        quotes: TRIPLE,
        keywords: "False None True and as assert async await break case class continue def del elif else except finally \
            for from global if import in is lambda match nonlocal not or pass raise return self try while with yield",
        types: "bool bytes complex dict float frozenset int list object set str tuple type",
        ..SCRIPT
    },
    Lang {
        names: "go golang",
        quotes: &[DOUBLE, SINGLE, quote("`", false, true)],
        keywords: "break case chan const continue default defer else fallthrough false for func go goto if import \
            interface iota map nil package range return select struct switch true type var",
        types: "any bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint \
            uint8 uint16 uint32 uint64 uintptr",
        ..CODE
    },
    Lang {
        names: "java",
        keywords: "abstract assert break case catch class continue default do else enum extends false final finally for \
            if implements import instanceof interface native new null package permits private protected public record \
            return sealed static super switch synchronized this throw throws transient true try var volatile while \
            yield",
        types: "boolean byte char double float int long short void",
        ..CODE
    },
    Lang {
        names: "csharp cs c#",
        keywords: "abstract as async await base break case catch checked class const continue default delegate do else \
            enum event explicit extern false finally fixed for foreach get goto if implicit in init interface internal \
            is lock nameof namespace new null operator out override params private protected public readonly record ref \
            return sealed set sizeof stackalloc static struct switch this throw true try typeof unchecked unsafe using \
            var virtual volatile when where while with yield",
        types: "bool byte char decimal double dynamic float int long object sbyte short string uint ulong ushort void",
        ..CODE
    },
    Lang {
        names: "kotlin kt kts",
        quotes: TRIPLE,
        keywords: "abstract actual annotation as break by catch class companion const constructor continue crossinline \
            data do else enum expect external false final finally for fun if import in infix init inline inner interface \
            internal is lateinit null object open operator out override package private protected public reified return \
            sealed super suspend tailrec this throw true try typealias val var vararg when where while",
        ..CODE
    },
    Lang {
        names: "swift",
        quotes: TRIPLE,
        keywords: "actor as associatedtype async await break case catch class continue convenience default defer deinit \
            do else enum extension fallthrough false fileprivate final for func guard if import in indirect init inout \
            internal is lazy let mutating nil nonisolated open operator override private protocol public repeat required \
            rethrows return self some static struct subscript super switch throw throws true try typealias unowned var \
            weak where while",
        ..CODE
    },
    Lang {
        names: "dart",
        quotes: TRIPLE,
        keywords: "abstract as assert async await break case catch class const continue covariant default do else enum \
            export extends extension external factory false final finally for get if implements import in is late \
            library mixin new null on operator part required rethrow return sealed set static super switch sync this \
            throw true try typedef var while with yield",
        types: "bool double dynamic int num void",
        ..CODE
    },
    Lang {
        names: "scala sc",
        quotes: TRIPLE,
        keywords: "abstract case catch class def do else enum export extends extension false final finally for given if \
            implicit import lazy match new null object override package private protected return sealed super then this \
            throw trait true try type using val var while with yield",
        ..CODE
    },
    Lang {
        names: "zig",
        block: None,
        keywords: "align allowzero and anytype asm async await break callconv catch comptime const continue defer else \
            enum errdefer error export extern false fn for if inline noalias null opaque or orelse packed pub resume \
            return struct suspend switch test threadlocal true try undefined union unreachable usingnamespace var \
            volatile while",
        types: "anyerror bool comptime_float comptime_int f16 f32 f64 i8 i16 i32 i64 isize noreturn type u8 u16 u32 u64 \
            usize void",
        ..CODE
    },
    Lang {
        names: "php",
        line: &["//", "#"],
        quotes: OPEN_ENDED,
        keywords: "abstract and array as break case catch class clone const continue declare default do echo else elseif \
            enum extends false final finally fn for foreach function global goto if implements include include_once \
            instanceof insteadof interface isset list match namespace new null or print private protected public \
            readonly require require_once return static switch throw trait true try unset use var while yield",
        types: "bool float int iterable mixed object string void",
        ..CODE
    },
    Lang {
        names: "ruby rb gemspec rake",
        quotes: OPEN_ENDED,
        keywords: "BEGIN END alias and begin break case class def defined do else elsif end ensure false for if in \
            module next nil not or private protected public raise redo require require_relative rescue retry return self \
            super then true undef unless until when while yield",
        ..SCRIPT
    },
    Lang {
        names: "lua",
        line: &["--"],
        block: Some(("--[[", "]]")),
        quotes: &[DOUBLE, SINGLE, Quote { open: "[[", close: "]]", escapes: false, lines: true }],
        keywords: "and break do else elseif end false for function goto if in local nil not or repeat return self then \
            true until while",
        capitals: false,
        ..CODE
    },
    Lang {
        names: "perl pl pm",
        quotes: OPEN_ENDED,
        keywords: "and die else elsif eq for foreach if last local my ne next no not or our package print return sub \
            unless until use while",
        ..SCRIPT
    },
    Lang {
        names: "r",
        keywords: "FALSE Inf NA NULL NaN TRUE break else for function if in library next repeat return while",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "julia jl",
        block: Some(("#=", "=#")),
        quotes: &[quote("\"\"\"", true, true), DOUBLE],
        keywords: "abstract baremodule begin break catch const continue do else elseif end export false finally for \
            function global if import in let local macro module mutable nothing primitive quote return struct true try \
            type using where while",
        ..SCRIPT
    },
    Lang {
        names: "elixir ex exs",
        quotes: TRIPLE,
        keywords: "after alias and case catch cond def defimpl defmacro defmodule defp defprotocol defstruct do else end \
            false fn for if import in nil not or quote raise receive require rescue true try unless use when with",
        ..SCRIPT
    },
    Lang {
        names: "haskell hs",
        line: &["--"],
        block: Some(("{-", "-}")),
        quotes: &[DOUBLE],
        keywords: "case class data deriving do else family forall foreign if import in infix infixl infixr instance let \
            module newtype of qualified then type where",
        ..CODE
    },
    Lang {
        names: "sql psql mysql sqlite",
        line: &["--"],
        quotes: &[quote("'", false, true), quote("\"", false, false)],
        keywords: "add all alter and as asc begin between by case check column commit constraint create cross database \
            default delete desc distinct drop else end exists false foreign from full function group having if in index \
            inner insert into is join key left like limit not null offset on or order outer over partition primary \
            references returning right rollback select set table then transaction trigger true union unique update using \
            values view when where with",
        types: "bigint blob boolean char date decimal double float int integer json jsonb numeric real serial smallint \
            text time timestamp uuid varchar",
        capitals: false,
        any_case: true,
        ..CODE
    },
    Lang {
        names: "proto protobuf graphql gql",
        line: &["//", "#"],
        keywords: "enum extend false fragment implements import input interface message mutation on oneof option \
            optional package query repeated required reserved returns rpc scalar schema service subscription syntax true \
            type union",
        types: "Boolean Float ID Int String bool bytes double fixed32 fixed64 float int32 int64 map string uint32 uint64",
        ..CODE
    },
    Lang {
        names: "wgsl",
        keywords: "break case const continue continuing default diagnostic discard else enable false fn for if let loop \
            override return struct switch true var while",
        types: "array atomic bool f16 f32 i32 mat2x2 mat3x3 mat4x4 ptr sampler texture_2d u32 vec2 vec2f vec3 vec3f \
            vec4 vec4f",
        ..CODE
    },
    Lang {
        names: "nix",
        block: Some(("/*", "*/")),
        quotes: &[quote("''", false, true), quote("\"", true, true)],
        keywords: "assert else false if import in inherit let null or rec then true with",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "bash sh shell zsh fish console shell-session shellsession bat cmd",
        kind: Kind::Shell,
        quotes: &[quote("\"", true, true), quote("'", false, true)],
        keywords: "break case continue do done elif else esac export fi for function if in local readonly return set \
            shift source then trap unset until while",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "powershell ps1 psm1 pwsh",
        kind: Kind::Shell,
        block: Some(("<#", "#>")),
        quotes: &[quote("\"", false, false), quote("'", false, false)],
        keywords: "begin break catch class continue do else elseif end exit finally for foreach function if in param \
            process return switch throw trap try until using while",
        capitals: false,
        any_case: true,
        ..SCRIPT
    },
    Lang {
        names: "dockerfile docker containerfile",
        kind: Kind::Shell,
        keywords: "ADD ARG AS CMD COPY ENTRYPOINT ENV EXPOSE FROM HEALTHCHECK LABEL ONBUILD RUN SHELL STOPSIGNAL USER \
            VOLUME WORKDIR",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "makefile make mk just justfile",
        kind: Kind::Data,
        keywords: "define else endef endif export ifdef ifeq ifndef ifneq include override",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "cmake",
        keywords: "else elseif endforeach endfunction endif endmacro endwhile foreach function if macro return while \
            AND NOT OR ON OFF TRUE FALSE PRIVATE PUBLIC INTERFACE REQUIRED STREQUAL VERSION",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "toml ini cfg conf properties env lock service desktop editorconfig gitconfig",
        kind: Kind::Data,
        line: &["#", ";"],
        quotes: TRIPLE,
        keywords: "false true",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "yaml yml",
        kind: Kind::Data,
        keywords: "False True false no null off on true yes",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "terraform tf hcl",
        kind: Kind::Data,
        line: &["#", "//"],
        block: Some(("/*", "*/")),
        keywords: "data false for if in locals module null output provider resource terraform true variable",
        capitals: false,
        ..SCRIPT
    },
    Lang {
        names: "json jsonc json5 jsonl ipynb",
        kind: Kind::Json,
        quotes: &[DOUBLE],
        keywords: "false null true",
        capitals: false,
        ..CODE
    },
    Lang { names: "css scss sass less", kind: Kind::Css, capitals: false, ..CODE },
    Lang {
        names: "html htm xhtml xml svg vue svelte astro plist",
        kind: Kind::Markup,
        line: &[],
        block: Some(("<!--", "-->")),
        capitals: false,
        ..CODE
    },
    Lang {
        names: "markdown md mdx",
        kind: Kind::Markdown,
        line: &[],
        block: Some(("<!--", "-->")),
        quotes: &[],
        capitals: false,
        ..CODE
    },
];
