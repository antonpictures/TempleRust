//! M5 Slice 3 (minimal, honest): `holyc2rust` HolyC -> Rust transpiler SKELETON.
//!
//! NOT full TempleOS HolyC. Verified SUBSET only, pure integer, `#![no_std]`
//! output, no floats, no heap in generated code. Mirrors the "read real source,
//! no silent wrong results" discipline of Slices 1-2.
//!
//! Supported HolyC subset:
//!   types: I64 -> i64, U64 -> u64, U8 -> u8, Bool -> bool, U0 -> ()
//!   decls: `I64 name(I64 a, I64 b, ...)`, `U0 name(...)`
//!   stmts: `{ }`, `;`, `type id;`, `type id = expr;`, `id = expr;`,
//!          `return expr;`, `return;` (U0), `if (e) s (else s)?`, `while (e) s`
//!   exprs: integer literals (dec/hex `0x`/octal `0`? NO octal; dec+hex only),
//!          identifiers, calls `id(args)`, parens, unary `! - ~`,
//!          binary `|| && == != < <= > >= + - * / %`
//!   HolyC: NO function prototypes required by US here (we emit source order;
//!          NOT yet reordering forward calls like HolyC does). NO default args,
//!          NO classes/CSubTypes, NO `U8 *`, NO `U8` strings, NO `Print`,
//!          NO HolyC `$`, NO `InU8/OutU8`, NO hooks, NO `Sin`/`Cos`, NO floats,
//!          NO preprocessor `#define`, NO `public/_intern/_extern`.
//!
//! Integer codegen: `i64` `wrapping_add/sub/mul/div/rem`. NOT silent, BUT
//! `wrapping_div(0)` PANICS in generated code (Terry x86 `idiv /0` faults;
//! Slice-1 `clamp_i64` no-panic does NOT extend here). Signed overflow WRAPS
//! (Terry x86 64-bit `add/sub/imul` wrap; Rust debug would panic; we emit
//! `wrapping_*`). `/`,`%` round toward ZERO (x86 `idiv`; Rust `wrapping_div`
//! same for signed). `i64::MIN / -1` `wrapping_div` -> `i64::MIN` (x86 would
//! #DE fault; NOT matched; marked). Bool `&&`/`||` NOT short-circuit-safe
//! here? -> generated `&&`/`||` short-circuit Rust; HolyC `&&`/`||` also
//! short-circuit. Comparisons -> bool. `!` bool not. `~` bitnot. NOT full match.
//!
//! This skeleton PROVES lexer+parser+codegen on a tiny real subset + a host
//! differential gate. `holyc2rust` CLI reads `.HC`, writes `.rs`. NOT reanchor.
//!
//! NOT reproduced from Terry (open): `_intern` `MinI64/MaxI64/SignI64/IC_STRLEN`,
//! `_CLAMP_I64` emission (we verified it but transpiler doesn't emit it),
//! `_CLAMP_U64`, `StrLen/StrCmp/StrCpy/StrNCmp/MemCpy/MemSet/MemCmp/MemSetI64`
//! calls (use Slice-2 `holyc::string` manually), `Sin`/`Cos`, `Print`,
//! classes, default args, `_extern/_intern`, `U8*`, strings, `for`, `switch`,
//! `do`, `goto`, `try`, namespaces, `public`, `const`, `extern`, preprocessor.

use std::env;
use std::fmt::Write as _;
use std::fs;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    // integers (dec/hex), identifiers, keywords
    Int(i64),
    Ident(String),
    // types
    TI64, TU64, TU8, TBool, TU0,
    // keywords
    If, Else, While, Return,
    // punctuation
    LParen, RParen, LBrace, RBrace, Semi, Comma, Assign,
    Eq, Ne, Lt, Le, Gt, Ge, And, Or, Not, BitNot, Plus, Minus, Star, Slash, Percent,
    Eof,
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Lexer<'a> {
    fn new(s: &'a str) -> Self { Lexer { s: s.as_bytes(), i: 0 } }

    fn skip_ws_comments(&mut self) {
        loop {
            while self.i < self.s.len() && (self.s[self.i] as char).is_whitespace() { self.i += 1; }
            // // line comments
            if self.i + 1 < self.s.len() && self.s[self.i] == b'/' && self.s[self.i + 1] == b'/' {
                while self.i < self.s.len() && self.s[self.i] != b'\n' { self.i += 1; }
                continue;
            }
            // /* */ block comments
            if self.i + 1 < self.s.len() && self.s[self.i] == b'/' && self.s[self.i + 1] == b'*' {
                self.i += 2;
                while self.i + 1 < self.s.len() && !(self.s[self.i] == b'*' && self.s[self.i + 1] == b'/') { self.i += 1; }
                self.i = (self.i + 2).min(self.s.len());
                continue;
            }
            break;
        }
    }

    fn next(&mut self) -> Result<Tok, String> {
        self.skip_ws_comments();
        if self.i >= self.s.len() { return Ok(Tok::Eof); }
        let c = self.s[self.i];
        // numbers: dec or 0x hex. NO octal, NO floats, NO `U64` suffix here.
        if c.is_ascii_digit() {
            let start = self.i;
            if c == b'0' && self.i + 1 < self.s.len() && (self.s[self.i + 1] | 0x20) == b'x' {
                self.i += 2;
                let hs = self.i;
                while self.i < self.s.len() && self.s[self.i].is_ascii_hexdigit() { self.i += 1; }
                let h = std::str::from_utf8(&self.s[hs..self.i]).map_err(|e| e.to_string())?;
                let v = i64::from_str_radix(h, 16).map_err(|e| format!("hex literal: {}", e))?;
                return Ok(Tok::Int(v));
            }
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() { self.i += 1; }
            let d = std::str::from_utf8(&self.s[start..self.i]).map_err(|e| e.to_string())?;
            let v: i64 = d.parse().map_err(|e| format!("int literal '{}': {}", d, e))?;
            return Ok(Tok::Int(v));
        }
        // identifiers / keywords / types
        if c == b'_' || c.is_ascii_alphabetic() {
            let start = self.i;
            while self.i < self.s.len() && (self.s[self.i] == b'_' || self.s[self.i].is_ascii_alphanumeric()) { self.i += 1; }
            let id = std::str::from_utf8(&self.s[start..self.i]).map_err(|e| e.to_string())?;
            return Ok(match id {
                "I64" => Tok::TI64, "U64" => Tok::TU64, "U8" => Tok::TU8,
                "Bool" => Tok::TBool, "U0" => Tok::TU0,
                "if" => Tok::If, "else" => Tok::Else, "while" => Tok::While, "return" => Tok::Return,
                _ => Tok::Ident(id.to_string()),
            });
        }
        // punctuation
        let two = if self.i + 1 < self.s.len() { [self.s[self.i], self.s[self.i + 1]] } else { [0, 0] };
        let two_str = match &two { [a, b] => format!("{}{}", *a as char, *b as char), };
        self.i += 1;
        Ok(match two_str.as_str() {
            "==" => { self.i += 1; Tok::Eq }
            "!=" => { self.i += 1; Tok::Ne }
            "<=" => { self.i += 1; Tok::Le }
            ">=" => { self.i += 1; Tok::Ge }
            "&&" => { self.i += 1; Tok::And }
            "||" => { self.i += 1; Tok::Or }
            _ => match c {
                b'(' => Tok::LParen, b')' => Tok::RParen, b'{' => Tok::LBrace, b'}' => Tok::RBrace,
                b';' => Tok::Semi, b',' => Tok::Comma, b'=' => Tok::Assign,
                b'<' => Tok::Lt, b'>' => Tok::Gt, b'!' => Tok::Not, b'~' => Tok::BitNot,
                b'+' => Tok::Plus, b'-' => Tok::Minus, b'*' => Tok::Star, b'/' => Tok::Slash, b'%' => Tok::Percent,
                _ => return Err(format!("unexpected char '{}' at {}", c as char, self.i - 1)),
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Ty { I64, U64, U8, Bool, U0 }

impl Ty {
    fn rust(&self) -> &'static str {
        match self { Ty::I64 => "i64", Ty::U64 => "u64", Ty::U8 => "u8", Ty::Bool => "bool", Ty::U0 => "()" }
    }
}

#[derive(Debug, Clone)]
enum Expr {
    Int(i64),
    Var(String),
    Call(String, Vec<Expr>),
    Un(UnOp, Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq)] enum UnOp { Not, Neg, BitNot }
#[derive(Debug, Clone, Copy, PartialEq)] enum BinOp { Or, And, Eq, Ne, Lt, Le, Gt, Ge, Add, Sub, Mul, Div, Rem }

#[derive(Debug, Clone)]
enum Stmt {
    Block(Vec<Stmt>),
    Empty,
    Expr(Expr),
    Decl(Ty, String, Option<Expr>),
    Assign(String, Expr),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>),
}

#[derive(Debug, Clone)]
struct Param { ty: Ty, name: String }

#[derive(Debug, Clone)]
struct Func { ret: Ty, name: String, params: Vec<Param>, body: Vec<Stmt> }

struct Parser<'a> { lex: Lexer<'a>, peeked: Option<Tok> }

impl<'a> Parser<'a> {
    fn new(s: &'a str) -> Self { Parser { lex: Lexer::new(s), peeked: None } }

    fn bump(&mut self) -> Result<Tok, String> {
        if let Some(t) = self.peeked.take() { return Ok(t); }
        self.lex.next()
    }
    fn peek(&mut self) -> Result<&Tok, String> {
        if self.peeked.is_none() { self.peeked = Some(self.lex.next()?); }
        Ok(self.peeked.as_ref().unwrap())
    }
    fn expect(&mut self, t: Tok) -> Result<(), String> {
        let got = self.bump()?;
        if got == t { Ok(()) } else { Err(format!("expected {:?}, got {:?}", t, got)) }
    }
    fn eat(&mut self, t: Tok) -> Result<bool, String> {
        if *self.peek()? == t { self.bump()?; Ok(true) } else { Ok(false) }
    }

    fn ty(&mut self) -> Result<Ty, String> {
        match self.bump()? {
            Tok::TI64 => Ok(Ty::I64), Tok::TU64 => Ok(Ty::U64), Tok::TU8 => Ok(Ty::U8),
            Tok::TBool => Ok(Ty::Bool), Tok::TU0 => Ok(Ty::U0),
            t => Err(format!("expected type, got {:?}", t)),
        }
    }

    fn program(&mut self) -> Result<Vec<Func>, String> {
        let mut fs = Vec::new();
        while *self.peek()? != Tok::Eof { fs.push(self.func()?); }
        Ok(fs)
    }

    fn func(&mut self) -> Result<Func, String> {
        let ret = self.ty()?;
        let name = match self.bump()? { Tok::Ident(n) => n, t => return Err(format!("expected name, got {:?}", t)) };
        self.expect(Tok::LParen)?;
        let mut params = Vec::new();
        if !self.eat(Tok::RParen)? {
            loop {
                let ty = self.ty()?;
                let pname = match self.bump()? { Tok::Ident(n) => n, t => return Err(format!("param name, got {:?}", t)) };
                params.push(Param { ty, name: pname });
                if self.eat(Tok::Comma)? { continue; }
                self.expect(Tok::RParen)?; break;
            }
        }
        self.expect(Tok::LBrace)?;
        let mut body = Vec::new();
        while *self.peek()? != Tok::RBrace { body.push(self.stmt()?); }
        self.expect(Tok::RBrace)?;
        Ok(Func { ret, name, params, body })
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        match self.peek()?.clone() {
            Tok::LBrace => { self.bump()?; let mut v=Vec::new(); while *self.peek()? != Tok::RBrace { v.push(self.stmt()?); } self.expect(Tok::RBrace)?; Ok(Stmt::Block(v)) }
            Tok::Semi => { self.bump()?; Ok(Stmt::Empty) }
            Tok::Return => { self.bump()?; if self.eat(Tok::Semi)? { Ok(Stmt::Return(None)) } else { let e=self.expr()?; self.expect(Tok::Semi)?; Ok(Stmt::Return(Some(e))) } }
            Tok::If => { self.bump()?; self.expect(Tok::LParen)?; let c=self.expr()?; self.expect(Tok::RParen)?; let t=self.stmt()?; let e= if self.eat(Tok::Else)? { Some(Box::new(self.stmt()?)) } else { None }; Ok(Stmt::If(c,Box::new(t),e)) }
            Tok::While => { self.bump()?; self.expect(Tok::LParen)?; let c=self.expr()?; self.expect(Tok::RParen)?; let b=self.stmt()?; Ok(Stmt::While(c,Box::new(b))) }
            Tok::TI64|Tok::TU64|Tok::TU8|Tok::TBool => {
                let ty=self.ty()?; let name=match self.bump()?{Tok::Ident(n)=>n,t=>return Err(format!("decl name, got {:?}",t))};
                let init= if self.eat(Tok::Assign)? { Some(self.expr()?) } else { None };
                self.expect(Tok::Semi)?; Ok(Stmt::Decl(ty,name,init))
            }
            Tok::Ident(name) => {
                self.bump()?;
                // HolyC expression-statement: `gr_line(...);`, `gr_plot(...);` calls.
                if *self.peek()? == Tok::LParen {
                    self.expect(Tok::LParen)?;
                    let mut args=Vec::new();
                    if !self.eat(Tok::RParen)? { loop { args.push(self.expr()?); if self.eat(Tok::Comma)? {continue;} self.expect(Tok::RParen)?; break; } }
                    self.expect(Tok::Semi)?;
                    return Ok(Stmt::Expr(Expr::Call(name,args)));
                }
                self.expect(Tok::Assign)?; let e=self.expr()?; self.expect(Tok::Semi)?; Ok(Stmt::Assign(name,e))
            }
            t => Err(format!("unexpected stmt token {:?}", t)),
        }
    }

    fn expr(&mut self) -> Result<Expr, String> { self.parse_or() }
    fn parse_or(&mut self)->Result<Expr,String>{ let mut e=self.parse_and()?; while self.eat(Tok::Or)? { e=Expr::Bin(BinOp::Or,Box::new(e),Box::new(self.parse_and()?)); } Ok(e) }
    fn parse_and(&mut self)->Result<Expr,String>{ let mut e=self.parse_eq()?; while self.eat(Tok::And)? { e=Expr::Bin(BinOp::And,Box::new(e),Box::new(self.parse_eq()?)); } Ok(e) }
    fn parse_eq(&mut self)->Result<Expr,String>{ let mut e=self.parse_rel()?; loop { if self.eat(Tok::Eq)? {e=Expr::Bin(BinOp::Eq,Box::new(e),Box::new(self.parse_rel()?));} else if self.eat(Tok::Ne)? {e=Expr::Bin(BinOp::Ne,Box::new(e),Box::new(self.parse_rel()?));} else {break;} } Ok(e) }
    fn parse_rel(&mut self)->Result<Expr,String>{ let mut e=self.parse_add()?; loop { if self.eat(Tok::Le)? {e=Expr::Bin(BinOp::Le,Box::new(e),Box::new(self.parse_add()?));} else if self.eat(Tok::Ge)? {e=Expr::Bin(BinOp::Ge,Box::new(e),Box::new(self.parse_add()?));} else if self.eat(Tok::Lt)? {e=Expr::Bin(BinOp::Lt,Box::new(e),Box::new(self.parse_add()?));} else if self.eat(Tok::Gt)? {e=Expr::Bin(BinOp::Gt,Box::new(e),Box::new(self.parse_add()?));} else {break;} } Ok(e) }
    fn parse_add(&mut self)->Result<Expr,String>{ let mut e=self.parse_mul()?; loop { if self.eat(Tok::Plus)? {e=Expr::Bin(BinOp::Add,Box::new(e),Box::new(self.parse_mul()?));} else if self.eat(Tok::Minus)? {e=Expr::Bin(BinOp::Sub,Box::new(e),Box::new(self.parse_mul()?));} else {break;} } Ok(e) }
    fn parse_mul(&mut self)->Result<Expr,String>{ let mut e=self.parse_un()?; loop { if self.eat(Tok::Star)? {e=Expr::Bin(BinOp::Mul,Box::new(e),Box::new(self.parse_un()?));} else if self.eat(Tok::Slash)? {e=Expr::Bin(BinOp::Div,Box::new(e),Box::new(self.parse_un()?));} else if self.eat(Tok::Percent)? {e=Expr::Bin(BinOp::Rem,Box::new(e),Box::new(self.parse_un()?));} else {break;} } Ok(e) }
    fn parse_un(&mut self)->Result<Expr,String>{ if self.eat(Tok::Not)? { Ok(Expr::Un(UnOp::Not,Box::new(self.parse_un()?))) } else if self.eat(Tok::Minus)? { Ok(Expr::Un(UnOp::Neg,Box::new(self.parse_un()?))) } else if self.eat(Tok::BitNot)? { Ok(Expr::Un(UnOp::BitNot,Box::new(self.parse_un()?))) } else { self.parse_primary() } }
    fn parse_primary(&mut self)->Result<Expr,String>{
        match self.bump()? {
            Tok::Int(v)=>Ok(Expr::Int(v)),
            Tok::LParen=>{ let e=self.expr()?; self.expect(Tok::RParen)?; Ok(e) }
            Tok::Ident(name)=>{ if self.eat(Tok::LParen)? { let mut args=Vec::new(); if !self.eat(Tok::RParen)? { loop { args.push(self.expr()?); if self.eat(Tok::Comma)? {continue;} self.expect(Tok::RParen)?; break; } } Ok(Expr::Call(name,args)) } else { Ok(Expr::Var(name)) } }
            t=>Err(format!("primary, got {:?}",t)),
        }
    }
}

fn emit_expr(out: &mut String, e: &Expr) {
    match e {
        Expr::Int(v) => { let _ = write!(out, "{}", v); }
        Expr::Var(n) => { out.push_str(n); }
        Expr::Call(n, args) => { out.push_str(n); out.push('('); for (i,a) in args.iter().enumerate() { if i>0 {out.push(',');} emit_expr(out,a); } out.push(')'); }
        Expr::Un(op, a) => { match op { UnOp::Not=>out.push('!'), UnOp::BitNot=>out.push('!'), UnOp::Neg=>out.push_str("-("), } emit_expr(out,a); if *op==UnOp::Neg {out.push(')');} }
        Expr::Bin(op,l,r) => {
            match op {
                BinOp::Add => { emit_wrap(out,"wrapping_add",l,r); }
                BinOp::Sub => { emit_wrap(out,"wrapping_sub",l,r); }
                BinOp::Mul => { emit_wrap(out,"wrapping_mul",l,r); }
                BinOp::Div => { emit_wrap(out,"wrapping_div",l,r); }
                BinOp::Rem => { emit_wrap(out,"wrapping_rem",l,r); }
                _ => {
                    out.push('('); emit_expr(out,l);
                    let sym = match op { BinOp::Or=>"||",BinOp::And=>"&&",BinOp::Eq=>"==",BinOp::Ne=>"!=",BinOp::Lt=>"<",BinOp::Le=>"<=",BinOp::Gt=>">",BinOp::Ge=>">=", _=>unreachable!() };
                    let _=write!(out," {} ",sym); emit_expr(out,r); out.push(')');
                }
            }
        }
    }
}

fn emit_wrap(out:&mut String, meth:&str, l:&Expr, r:&Expr) {
    emit_expr(out,l); let _=write!(out,".{}(",meth); emit_expr(out,r); out.push(')');
}

fn emit_stmt(out:&mut String, s:&Stmt, ind:usize) {
    let pad=|o:&mut String| { for _ in 0..ind {o.push_str("    ");} };
    match s {
        Stmt::Empty=>{}
        Stmt::Expr(e)=>{ pad(out); emit_expr(out,e); out.push_str(";\n"); }
        Stmt::Block(v)=>{ pad(out);out.push_str("{\n"); for x in v {emit_stmt(out,x,ind+1);} pad(out);out.push_str("}\n"); }
        Stmt::Decl(ty,n,init)=>{ pad(out); let _=write!(out,"let mut {}: {}",n,ty.rust()); if let Some(e)=init {out.push_str(" = ");emit_expr(out,e);} out.push_str(";\n"); }
        Stmt::Assign(n,e)=>{ pad(out); out.push_str(n); out.push_str(" = "); emit_expr(out,e); out.push_str(";\n"); }
        Stmt::Return(None)=>{ pad(out); out.push_str("return;\n"); }
        Stmt::Return(Some(e))=>{ pad(out); out.push_str("return "); emit_expr(out,e); out.push_str(";\n"); }
        Stmt::If(c,t,el)=>{ pad(out); out.push_str("if "); emit_expr(out,c); out.push_str(" {\n"); emit_stmt(out,t,ind+1); pad(out); out.push('}'); if let Some(e)=el { out.push_str(" else {\n"); emit_stmt(out,e,ind+1); pad(out); out.push('}'); } out.push('\n'); }
        Stmt::While(c,b)=>{ pad(out); out.push_str("while "); emit_expr(out,c); out.push_str(" {\n"); emit_stmt(out,b,ind+1); pad(out); out.push_str("}\n"); }
    }
}

pub fn transpile(src:&str)->Result<String,String> {
    let mut p=Parser::new(src);
    let funcs=p.program()?;
    let mut out=String::new();
    out.push_str("// generated by holyc2rust (M5 Slice 3 minimal subset)\n#![no_std]\n\n");
    for f in &funcs {
        let _=write!(out,"pub fn {}(",f.name);
        for (i,param) in f.params.iter().enumerate() { if i>0 {out.push(',');} let _=write!(out,"{}: {}",param.name,param.ty.rust()); }
        let _=write!(out,") -> {} {{\n",f.ret.rust());
        for s in &f.body { emit_stmt(&mut out,s,1); }
        out.push_str("}\n\n");
    }
    Ok(out)
}

fn main() {
    let args:Vec<String>=env::args().collect();
    if args.len()!=3 { eprintln!("usage: holyc2rust <in.HC> <out.rs>"); std::process::exit(2); }
    let src=match fs::read_to_string(&args[1]) { Ok(s)=>s, Err(e)=>{eprintln!("read {}: {}",args[1],e); std::process::exit(1);} };
    match transpile(&src) { Ok(rs)=>{ if let Err(e)=fs::write(&args[2],rs){eprintln!("write {}: {}",args[2],e);std::process::exit(1);} } Err(e)=>{eprintln!("transpile: {}",e);std::process::exit(1);} }
}

// `UnOp::BitNot` in generated `!` for integers: Rust `!x` bitnot for i64; for bool `!`. NOT full match marked.
