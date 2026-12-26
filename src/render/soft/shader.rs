//! Custom shaders without a GPU: walks through what naga made of the WGSL, for 64 pixels at a time.
//!
//! Every value of every function has its place in one block of memory: WGSL knows no recursion. A place is a row of
//! cells, and a cell has 64 lanes, one for each pixel. A pointer is the number of a cell, which can differ per lane.

use super::{super::wgsl, Area, LayerData, Program, Surface};
use crate::scene::ShaderQuad;
use naga::{Arena, BinaryOperator as B, Expression as E, Function, Handle, Literal, MathFunction as M, Module, ScalarKind as K, Statement as S, SwitchValue, TypeInner as T, proc::TypeResolution};
use std::cell::RefCell;

/// Two lines of 32 pixels, so there are neighbours to compare with.
const N: usize = 64;
const ACROSS: usize = 32;
type Lane = [u32; N];
const ALL: Lane = [u32::MAX; N];
/// Rounds of a loop before it counts as endless.
const ROUNDS: u32 = 20_000;

type Res<T> = Result<T, String>;

#[derive(Clone, Copy)]
struct Place {
    at: usize,
    /// Cells.
    n: usize,
    kind: K,
    /// Of a matrix, otherwise 0.
    rows: usize,
    /// How far behind the pointer it was made from this one points.
    skip: usize,
    /// What an index counts: cells of one part, and how many parts there are.
    part: (usize, usize),
    pointer: bool,
    /// Has the same value in every run.
    fixed: bool,
}

#[derive(Default)]
struct Values {
    all: Vec<Place>,
    args: Vec<(usize, usize)>,
    /// Where they are, how large, and what they start with.
    locals: Vec<(usize, usize, Option<Handle<E>>)>,
    result: usize,
}

struct Machine {
    module: Module,
    /// Of the module's constants, and of each function; the entry point comes last.
    fixed: Values,
    functions: Vec<Values>,
    globals: Vec<(usize, usize, Option<Handle<E>>)>,
    /// The cell that says which pixels were given up.
    gone: usize,
    entry: usize,
    /// What memory looks like before a run.
    start: Vec<Lane>,
}

/// Lanes that left a loop or go on with its next round.
#[derive(Default)]
struct Left {
    out: Option<Lane>,
    next: Option<Lane>,
}

fn f(v: u32) -> f32 {
    f32::from_bits(v)
}
fn both(a: &Lane, b: &Lane, op: impl Fn(u32, u32) -> u32) -> Lane {
    std::array::from_fn(|i| op(a[i], b[i]))
}
fn any(a: &Lane) -> bool {
    a.iter().any(|v| *v != 0)
}
fn add(to: &mut Option<Lane>, on: &Lane) {
    *to = Some(both(to.as_ref().unwrap_or(&[0; N]), on, |a, b| a | b));
}

/// Cells it takes, kind of numbers, rows, and what an index counts.
type Shape = (usize, K, usize, (usize, usize));

fn shape(m: &Module, t: &T) -> Res<Shape> {
    let of = |h| shape(m, &m.types[h].inner);
    let number = |s: naga::Scalar| if s.width == 4 || s.kind == K::Bool { Ok(s.kind) } else { Err("only numbers of 32 bits".to_string()) };
    Ok(match t {
        T::Scalar(s) => (1, number(*s)?, 0, (1, 1)),
        T::Vector { size, scalar } => (*size as usize, number(*scalar)?, 0, (1, *size as usize)),
        T::Matrix { columns, rows, scalar } => (*columns as usize * *rows as usize, number(*scalar)?, *rows as usize, (*rows as usize, *columns as usize)),
        T::Array { base, size: naga::ArraySize::Constant(n), .. } => {
            let b = of(*base)?;
            (b.0 * n.get() as usize, b.1, 0, (b.0, n.get() as usize))
        }
        T::Struct { members, .. } => {
            let n = members.iter().map(|s| of(s.ty).map(|s| s.0)).sum::<Res<usize>>()?;
            (n, K::Uint, 0, (1, n))
        }
        T::Pointer { base, .. } => (1, K::Uint, 0, of(*base)?.3),
        T::ValuePointer { size, .. } => (1, K::Uint, 0, (1, size.map_or(1, |s| s as usize))),
        _ => return Err("textures, buffers and the like".into()),
    })
}

impl Machine {
    fn new(module: Module, info: &naga::valid::ModuleInfo) -> Res<Machine> {
        let mut m = Machine { module, fixed: Values::default(), functions: vec![], globals: vec![], gone: 0, entry: 0, start: vec![] };
        let module = std::mem::take(&mut m.module);
        let mut room = |mem: &mut Vec<Lane>, n: usize| {
            mem.resize(mem.len() + n, [0; N]);
            mem.len() - n
        };
        m.gone = room(&mut m.start, 1);
        m.fixed = m.places(&module, &module.global_expressions, |h| &info[h], Values::default(), &mut room)?;
        for (_, g) in module.global_variables.iter() {
            let n = shape(&module, &module.types[g.ty].inner)?.0;
            m.globals.push((room(&mut m.start, n), n, g.init));
        }
        let entry = module.entry_points.iter().position(|e| e.name == "hayai_main").ok_or("no entry point")?;
        m.entry = entry;
        let all = module.functions.iter().map(|(h, f)| (f, &info[h])).chain([(&module.entry_points[entry].function, info.get_entry_point(entry))]);
        for (f, info) in all {
            let mut v = Values::default();
            for a in &f.arguments {
                let n = shape(&module, &module.types[a.ty].inner)?.0;
                v.args.push((room(&mut m.start, n), n));
            }
            for (_, l) in f.local_variables.iter() {
                let n = shape(&module, &module.types[l.ty].inner)?.0;
                v.locals.push((room(&mut m.start, n), n, l.init));
            }
            v.result = match &f.result {
                Some(r) => room(&mut m.start, shape(&module, &module.types[r.ty].inner)?.0),
                None => 0,
            };
            let v = m.places(&module, &f.expressions, |h| &info[h].ty, v, &mut room)?;
            // Once each, to see whether all of them are known here.
            let mut scratch = m.start.clone();
            for (h, e) in f.expressions.iter().filter(|(h, _)| !v.all[h.index()].fixed) {
                m.value(&mut scratch, &f.expressions, &v, h).map_err(|e2| format!("{e2} ({e:?})"))?;
            }
            known(&f.body)?;
            m.functions.push(v);
        }
        m.module = module;
        Ok(m)
    }

    /// Finds a place for every expression and works out those that never change.
    fn places<'a>(&mut self, module: &'a Module, of: &Arena<E>, ty: impl Fn(Handle<E>) -> &'a TypeResolution, mut v: Values, room: &mut impl FnMut(&mut Vec<Lane>, usize) -> usize) -> Res<Values> {
        for (h, e) in of.iter() {
            let t = ty(h).inner_with(&module.types);
            let (n, kind, rows, part) = shape(module, t)?;
            let pointer = matches!(t, T::Pointer { .. } | T::ValuePointer { .. });
            let mut p = Place { at: 0, n, kind, rows, skip: 0, part, pointer, fixed: true };
            let is = |h: &Handle<E>| v.all[h.index()].fixed;
            let mut work = true;
            match e {
                E::Constant(c) => (p.at, work) = (self.fixed.all[module.constants[*c].init.index()].at, false),
                E::FunctionArgument(i) => (p.at, p.fixed, work) = (v.args[*i as usize].0, false, false),
                E::AccessIndex { base, index } if !v.all[base.index()].pointer => {
                    let b = v.all[base.index()];
                    (p.at, p.fixed, work) = (b.at + self.offset(module, ty(*base).inner_with(&module.types), *index)?, b.fixed, false);
                }
                E::AccessIndex { base, index } => {
                    p.skip = match ty(*base).inner_with(&module.types) {
                        T::Pointer { base, .. } => self.offset(module, &module.types[*base].inner, *index)?,
                        _ => *index as usize,
                    };
                    p.fixed = is(base);
                }
                E::Literal(_) | E::ZeroValue(_) | E::GlobalVariable(_) | E::LocalVariable(_) => {}
                E::Compose { components, .. } => p.fixed = components.iter().all(is),
                E::Splat { value, .. } => p.fixed = is(value),
                E::Swizzle { vector, .. } => p.fixed = is(vector),
                E::Unary { expr, .. } | E::As { expr, .. } => p.fixed = is(expr),
                E::Binary { left, right, .. } => p.fixed = is(left) && is(right),
                _ => p.fixed = false,
            }
            if work {
                p.at = room(&mut self.start, n);
            }
            v.all.push(p);
            if work && p.fixed {
                let mut mem = std::mem::take(&mut self.start);
                let done = match e {
                    E::GlobalVariable(g) => {
                        mem[p.at] = [self.globals[g.index()].0 as u32; N];
                        Ok(())
                    }
                    E::LocalVariable(l) => {
                        mem[p.at] = [v.locals[l.index()].0 as u32; N];
                        Ok(())
                    }
                    _ => self.value(&mut mem, of, &v, h),
                };
                self.start = mem;
                done?;
            }
        }
        Ok(v)
    }

    /// How many cells into a value its part number `i` starts.
    fn offset(&self, m: &Module, t: &T, i: u32) -> Res<usize> {
        match t {
            T::Struct { members, .. } => members[..i as usize].iter().map(|s| shape(m, &m.types[s.ty].inner).map(|s| s.0)).sum(),
            t => Ok(shape(m, t)?.3.0 * i as usize),
        }
    }

    fn value(&self, mem: &mut [Lane], of: &Arena<E>, v: &Values, h: Handle<E>) -> Res<()> {
        let to = v.all[h.index()];
        let place = |h: &Handle<E>| v.all[h.index()];
        // One value for all of them counts for each.
        let cell = |mem: &[Lane], p: Place, i: usize| mem[p.at + if p.n == 1 { 0 } else { i }];
        match &of[h] {
            E::Literal(l) => {
                mem[to.at] = [match *l {
                    Literal::F32(v) => v.to_bits(),
                    Literal::U32(v) => v,
                    Literal::I32(v) => v as u32,
                    Literal::Bool(v) => v as u32,
                    _ => return Err("only numbers of 32 bits".into()),
                }; N]
            }
            E::ZeroValue(_) => mem[to.at..][..to.n].fill([0; N]),
            E::Compose { components, .. } => {
                let mut at = to.at;
                for p in components.iter().map(place) {
                    mem.copy_within(p.at..p.at + p.n, at);
                    at += p.n;
                }
            }
            E::Splat { value, .. } => {
                let v = mem[place(value).at];
                mem[to.at..][..to.n].fill(v);
            }
            E::Swizzle { vector, pattern, .. } => {
                let from = place(vector).at;
                (0..to.n).for_each(|i| mem[to.at + i] = mem[from + pattern[i] as usize]);
            }
            E::Access { base, index } => {
                let (b, i) = (place(base), mem[place(index).at]);
                let (size, count) = (b.part.0 as u32, b.part.1 as u32);
                // Outside of it there is nothing: the last one instead, as a negative index is a very large one.
                let at: Lane = std::array::from_fn(|l| i[l].min(count - 1) * size + if b.pointer { mem[b.at][l] } else { b.at as u32 });
                if to.pointer { mem[to.at] = at } else { gather(mem, &at, to) }
            }
            E::AccessIndex { base, .. } if to.pointer => mem[to.at] = mem[place(base).at].map(|a| a + to.skip as u32),
            E::Load { pointer } => {
                let at = mem[place(pointer).at];
                gather(mem, &at, to)
            }
            E::Unary { op, expr } => {
                let a = place(expr);
                for i in 0..to.n {
                    mem[to.at + i] = mem[a.at + i].map(|v| match op {
                        naga::UnaryOperator::Negate if to.kind == K::Float => v ^ 1 << 31,
                        naga::UnaryOperator::Negate => v.wrapping_neg(),
                        naga::UnaryOperator::LogicalNot => v ^ 1,
                        naga::UnaryOperator::BitwiseNot => !v,
                    });
                }
            }
            E::Binary { op, left, right } => {
                let (a, b) = (place(left), place(right));
                if *op == B::Multiply && (a.rows > 0 || b.rows > 0) && a.n > 1 && b.n > 1 {
                    // A vector on the left is one line, on the right one column.
                    let (lines, inner) = if a.rows > 0 { (a.rows, a.n / a.rows) } else { (1, a.n) };
                    let (x, y) = (floats(mem, a), floats(mem, b));
                    for i in 0..to.n {
                        let (line, column) = (i % lines, i / lines);
                        mem[to.at + i] = std::array::from_fn(|l| (0..inner).map(|k| x[k * lines + line][l] * y[column * inner + k][l]).sum::<f32>().to_bits());
                    }
                    return Ok(());
                }
                let f = operator(*op, a.kind).ok_or("an operator")?;
                for i in 0..to.n {
                    mem[to.at + i] = f(&cell(mem, a, i), &cell(mem, b, i));
                }
            }
            E::Select { condition, accept, reject } => {
                let (c, a, b) = (place(condition), place(accept), place(reject));
                for i in 0..to.n {
                    let (c, a, b) = (cell(mem, c, i), mem[a.at + i], mem[b.at + i]);
                    mem[to.at + i] = std::array::from_fn(|l| if c[l] != 0 { a[l] } else { b[l] });
                }
            }
            E::Derivative { axis, expr, .. } => {
                let a = place(expr);
                let along = |v: &Lane, by: usize| -> [f32; N] { std::array::from_fn(|l| f(v[l | by]) - f(v[l & !by])) };
                for i in 0..to.n {
                    let v = mem[a.at + i];
                    let (x, y) = (along(&v, 1), along(&v, ACROSS));
                    mem[to.at + i] = std::array::from_fn(|l| match axis {
                        naga::DerivativeAxis::X => x[l],
                        naga::DerivativeAxis::Y => y[l],
                        naga::DerivativeAxis::Width => x[l].abs() + y[l].abs(),
                    }.to_bits());
                }
            }
            E::Relational { fun, argument } => {
                let a = place(argument);
                let all = mem[a.at..][..a.n].iter();
                mem[to.at] = match fun {
                    naga::RelationalFunction::All => all.fold([1; N], |a, b| both(&a, b, |a, b| a & b)),
                    naga::RelationalFunction::Any => all.fold([0; N], |a, b| both(&a, b, |a, b| a | b)),
                    _ => return Err("a test".into()),
                }
            }
            E::Math { fun, arg, arg1, arg2, .. } => {
                let a = place(arg);
                let (b, c) = (arg1.as_ref().map_or(a, place), arg2.as_ref().map_or(a, place));
                if whole(*fun) {
                    let out = vectors(*fun, &floats(mem, a), &floats(mem, b), &mem[c.at], a.rows).ok_or("a function")?;
                    for (o, v) in mem[to.at..][..to.n].iter_mut().zip(out) {
                        *o = v.map(f32::to_bits);
                    }
                    return Ok(());
                }
                for i in 0..to.n {
                    let (x, y, z) = (cell(mem, a, i), cell(mem, b, i), cell(mem, c, i));
                    mem[to.at + i] = math(*fun, a.kind, &x, &y, &z).ok_or("a function")?;
                }
            }
            E::As { expr, target } => {
                let (a, new) = (place(expr), target.kind);
                for i in 0..to.n {
                    mem[to.at + i] = mem[a.at + i].map(|v| match (a.kind, new) {
                        (K::Float, K::Sint) => f(v) as i32 as u32,
                        (K::Float, K::Uint) => f(v) as u32,
                        (K::Float, K::Bool) => (f(v) != 0.0) as u32,
                        (K::Sint, K::Float) => (v as i32 as f32).to_bits(),
                        (K::Uint | K::Bool, K::Float) => (v as f32).to_bits(),
                        (_, K::Bool) => (v != 0) as u32,
                        _ => v,
                    });
                }
            }
            E::Bitcast { expr, .. } => {
                let a = place(expr);
                mem.copy_within(a.at..a.at + a.n, to.at);
            }
            // Written by the call, or a part of something else.
            E::CallResult(_) | E::FunctionArgument(_) | E::Constant(_) | E::AccessIndex { .. } => {}
            _ => return Err("something".into()),
        }
        Ok(())
    }

    fn call(&self, mem: &mut [Lane], f: &Function, v: &Values, on: &Lane) {
        for &(at, n, init) in &v.locals {
            match init {
                Some(i) => {
                    let from = v.all[i.index()].at;
                    mem.copy_within(from..from + n, at);
                }
                None => mem[at..at + n].fill([0; N]),
            }
        }
        self.block(mem, f, v, &f.body, *on, &mut Left::default());
    }

    /// Runs statements for the lanes that are `on`. Returns those that are still there at the end.
    fn block(&self, mem: &mut [Lane], f: &Function, v: &Values, b: &naga::Block, mut on: Lane, left: &mut Left) -> Lane {
        let is = |mem: &[Lane], h: &Handle<E>| mem[v.all[h.index()].at].map(|v| if v != 0 { u32::MAX } else { 0 });
        for s in b.iter() {
            if !any(&on) {
                break;
            }
            match s {
                S::Emit(r) => {
                    for h in r.clone().filter(|h| !v.all[h.index()].fixed) {
                        // All were tried before.
                        _ = self.value(mem, &f.expressions, v, h);
                    }
                }
                S::Block(b) => on = self.block(mem, f, v, b, on, left),
                S::If { condition, accept, reject } => {
                    let c = is(mem, condition);
                    let (yes, no) = (both(&on, &c, |a, b| a & b), both(&on, &c, |a, b| a & !b));
                    let a = self.block(mem, f, v, accept, yes, left);
                    let b = self.block(mem, f, v, reject, no, left);
                    on = both(&a, &b, |a, b| a | b);
                }
                S::Switch { selector, cases } => {
                    let s = mem[v.all[selector.index()].at];
                    let mut inner = Left { next: left.next, out: None };
                    let mut rest = on;
                    let hits: Vec<Lane> = cases.iter().map(|c| match c.value {
                        SwitchValue::I32(n) => s.map(|s| if s == n as u32 { u32::MAX } else { 0 }),
                        SwitchValue::U32(n) => s.map(|s| if s == n { u32::MAX } else { 0 }),
                        SwitchValue::Default => [0; N],
                    }).collect();
                    hits.iter().for_each(|h| rest = both(&rest, h, |a, b| a & !b));
                    let mut fall = [0; N];
                    let mut done = [0; N];
                    for (c, h) in cases.iter().zip(&hits) {
                        let own = if c.value == SwitchValue::Default { rest } else { both(&on, h, |a, b| a & b) };
                        let after = self.block(mem, f, v, &c.body, both(&own, &fall, |a, b| a | b), &mut inner);
                        fall = if c.fall_through { after } else { [0; N] };
                        if !c.fall_through {
                            done = both(&done, &after, |a, b| a | b);
                        }
                    }
                    on = both(&done, &inner.out.unwrap_or([0; N]), |a, b| a | b);
                    left.next = inner.next;
                }
                S::Loop { body, continuing, break_if } => {
                    let mut inner = Left::default();
                    for round in 0.. {
                        inner.next = None;
                        let after = self.block(mem, f, v, body, on, &mut inner);
                        on = both(&after, &inner.next.unwrap_or([0; N]), |a, b| a | b);
                        on = self.block(mem, f, v, continuing, on, &mut inner);
                        if let Some(c) = break_if {
                            let c = is(mem, c);
                            add(&mut inner.out, &both(&on, &c, |a, b| a & b));
                            on = both(&on, &c, |a, b| a & !b);
                        }
                        if !any(&on) || round > ROUNDS {
                            break;
                        }
                    }
                    on = inner.out.unwrap_or([0; N]);
                }
                S::Break => {
                    add(&mut left.out, &on);
                    on = [0; N];
                }
                S::Continue => {
                    add(&mut left.next, &on);
                    on = [0; N];
                }
                S::Return { value } => {
                    if let Some(p) = value.map(|h| v.all[h.index()]) {
                        for i in 0..p.n {
                            let from = mem[p.at + i];
                            put(&mut mem[v.result + i], &from, &on);
                        }
                    }
                    on = [0; N];
                }
                S::Kill => {
                    put(&mut mem[self.gone], &ALL, &on);
                    on = [0; N];
                }
                S::Store { pointer, value } => {
                    let (at, p) = (mem[v.all[pointer.index()].at], v.all[value.index()]);
                    for i in 0..p.n {
                        let from = mem[p.at + i];
                        if at.iter().all(|a| *a == at[0]) {
                            put(&mut mem[at[0] as usize + i], &from, &on);
                        } else {
                            (0..N).filter(|l| on[*l] != 0).for_each(|l| mem[at[l] as usize + i][l] = from[l]);
                        }
                    }
                }
                S::Call { function, arguments, result } => {
                    let to = &self.functions[function.index()];
                    for (a, (at, n)) in arguments.iter().zip(&to.args) {
                        let from = v.all[a.index()].at;
                        mem.copy_within(from..from + n, *at);
                    }
                    self.call(mem, &self.module.functions[*function], to, &on);
                    if let Some(p) = result.map(|r| v.all[r.index()]) {
                        mem.copy_within(to.result..to.result + p.n, p.at);
                    }
                }
                _ => {}
            }
        }
        on
    }

    /// The colours of 64 pixels.
    fn run(&self, mem: &mut [Lane], input: &[Lane]) -> [[f32; N]; 4] {
        for &(at, n, init) in &self.globals {
            match init {
                Some(i) => {
                    let from = self.fixed.all[i.index()].at;
                    mem.copy_within(from..from + n, at);
                }
                None => mem[at..at + n].fill([0; N]),
            }
        }
        let main = self.functions.last().unwrap();
        mem[main.args[0].0..][..input.len()].copy_from_slice(input);
        mem[main.result..][..4].fill([0; N]);
        mem[self.gone] = [0; N];
        self.call(mem, &self.module.entry_points[self.entry].function, main, &ALL);
        let gone = mem[self.gone];
        std::array::from_fn(|i| both(&mem[main.result + i], &gone, |v, g| v & !g).map(f))
    }
}

fn put(to: &mut Lane, from: &Lane, on: &Lane) {
    for l in 0..N {
        to[l] = from[l] & on[l] | to[l] & !on[l];
    }
}

/// Reads a value from the cells the lanes point at.
fn gather(mem: &mut [Lane], at: &Lane, to: Place) {
    if at.iter().all(|a| *a == at[0]) {
        return mem.copy_within(at[0] as usize..at[0] as usize + to.n, to.at);
    }
    for i in 0..to.n {
        mem[to.at + i] = std::array::from_fn(|l| mem[at[l] as usize + i][l]);
    }
}

fn floats(mem: &[Lane], p: Place) -> Vec<[f32; N]> {
    mem[p.at..][..p.n].iter().map(|l| l.map(f)).collect()
}

fn known(b: &naga::Block) -> Res<()> {
    b.iter().try_for_each(|s| match s {
        S::Emit(_) | S::Break | S::Continue | S::Return { .. } | S::Kill | S::Store { .. } | S::Call { .. } => Ok(()),
        S::Block(b) => known(b),
        S::If { accept, reject, .. } => known(accept).and(known(reject)),
        S::Switch { cases, .. } => cases.iter().try_for_each(|c| known(&c.body)),
        S::Loop { body, continuing, .. } => known(body).and(known(continuing)),
        _ => Err("a statement".into()),
    })
}

fn operator(op: B, kind: K) -> Option<fn(&Lane, &Lane) -> Lane> {
    macro_rules! on { ($a:ident, $b:ident, $x:expr) => { |a, b| both(a, b, |$a, $b| $x) } }
    macro_rules! floats { ($a:ident, $b:ident, $x:expr) => { |a, b| both(a, b, |a, b| { let ($a, $b) = (f(a), f(b)); $x }) } }
    Some(match (op, kind) {
        (B::Add, K::Float) => floats!(a, b, (a + b).to_bits()),
        (B::Subtract, K::Float) => floats!(a, b, (a - b).to_bits()),
        (B::Multiply, K::Float) => floats!(a, b, (a * b).to_bits()),
        (B::Divide, K::Float) => floats!(a, b, (a / b).to_bits()),
        (B::Modulo, K::Float) => floats!(a, b, (a - b * (a / b).trunc()).to_bits()),
        (B::Equal, K::Float) => floats!(a, b, (a == b) as u32),
        (B::NotEqual, K::Float) => floats!(a, b, (a != b) as u32),
        (B::Less, K::Float) => floats!(a, b, (a < b) as u32),
        (B::LessEqual, K::Float) => floats!(a, b, (a <= b) as u32),
        (B::Greater, K::Float) => floats!(a, b, (a > b) as u32),
        (B::GreaterEqual, K::Float) => floats!(a, b, (a >= b) as u32),
        (B::Add, _) => on!(a, b, a.wrapping_add(b)),
        (B::Subtract, _) => on!(a, b, a.wrapping_sub(b)),
        (B::Multiply, _) => on!(a, b, a.wrapping_mul(b)),
        (B::Divide, K::Sint) => on!(a, b, if b == 0 { a } else { (a as i32).wrapping_div(b as i32) as u32 }),
        (B::Modulo, K::Sint) => on!(a, b, if b == 0 { 0 } else { (a as i32).wrapping_rem(b as i32) as u32 }),
        (B::Divide, _) => on!(a, b, a.checked_div(b).unwrap_or(a)),
        (B::Modulo, _) => on!(a, b, a.checked_rem(b).unwrap_or(0)),
        (B::Equal, _) => on!(a, b, (a == b) as u32),
        (B::NotEqual, _) => on!(a, b, (a != b) as u32),
        (B::Less, K::Sint) => on!(a, b, ((a as i32) < b as i32) as u32),
        (B::LessEqual, K::Sint) => on!(a, b, (a as i32 <= b as i32) as u32),
        (B::Greater, K::Sint) => on!(a, b, (a as i32 > b as i32) as u32),
        (B::GreaterEqual, K::Sint) => on!(a, b, (a as i32 >= b as i32) as u32),
        (B::Less, _) => on!(a, b, (a < b) as u32),
        (B::LessEqual, _) => on!(a, b, (a <= b) as u32),
        (B::Greater, _) => on!(a, b, (a > b) as u32),
        (B::GreaterEqual, _) => on!(a, b, (a >= b) as u32),
        (B::And | B::LogicalAnd, _) => on!(a, b, a & b),
        (B::InclusiveOr | B::LogicalOr, _) => on!(a, b, a | b),
        (B::ExclusiveOr, _) => on!(a, b, a ^ b),
        (B::ShiftLeft, _) => on!(a, b, a.wrapping_shl(b)),
        (B::ShiftRight, K::Sint) => on!(a, b, (a as i32).wrapping_shr(b) as u32),
        (B::ShiftRight, _) => on!(a, b, a.wrapping_shr(b)),
    })
}

/// Functions of each number on its own.
fn math(fun: M, kind: K, x: &Lane, y: &Lane, z: &Lane) -> Option<Lane> {
    let all = |op: &dyn Fn(u32, u32, u32) -> u32| std::array::from_fn(|l| op(x[l], y[l], z[l]));
    if kind != K::Float {
        let signed = kind == K::Sint;
        let less = |a: u32, b: u32| if signed { (a as i32) < b as i32 } else { a < b };
        let (min, max) = (|a, b| if less(b, a) { b } else { a }, |a, b| if less(a, b) { b } else { a });
        return Some(match fun {
            M::Abs if signed => all(&|a, _, _| (a as i32).unsigned_abs()),
            M::Abs => *x,
            M::Min => all(&|a, b, _| min(a, b)),
            M::Max => all(&|a, b, _| max(a, b)),
            M::Clamp => all(&|a, b, c| min(max(a, b), c)),
            M::Sign => all(&|a, _, _| (a as i32).signum() as u32),
            M::CountOneBits => all(&|a, _, _| a.count_ones()),
            M::ReverseBits => all(&|a, _, _| a.reverse_bits()),
            _ => return None,
        });
    }
    macro_rules! each { (|$a:ident, $b:ident, $c:ident| $x:expr) => { std::array::from_fn(|l| { let ($a, $b, $c) = (f(x[l]), f(y[l]), f(z[l])); let v: f32 = $x; v.to_bits() }) } }
    Some(match fun {
        M::Abs => each!(|a, _b, _c| a.abs()),
        M::Min => each!(|a, b, _c| a.min(b)),
        M::Max => each!(|a, b, _c| a.max(b)),
        M::Clamp => each!(|a, b, c| a.max(b).min(c)),
        M::Saturate => each!(|a, _b, _c| a.clamp(0.0, 1.0)),
        M::Cos => each!(|a, _b, _c| a.cos()),
        M::Cosh => each!(|a, _b, _c| a.cosh()),
        M::Sin => each!(|a, _b, _c| a.sin()),
        M::Sinh => each!(|a, _b, _c| a.sinh()),
        M::Tan => each!(|a, _b, _c| a.tan()),
        M::Tanh => each!(|a, _b, _c| a.tanh()),
        M::Acos => each!(|a, _b, _c| a.acos()),
        M::Asin => each!(|a, _b, _c| a.asin()),
        M::Atan => each!(|a, _b, _c| a.atan()),
        M::Atan2 => each!(|a, b, _c| a.atan2(b)),
        M::Asinh => each!(|a, _b, _c| a.asinh()),
        M::Acosh => each!(|a, _b, _c| a.acosh()),
        M::Atanh => each!(|a, _b, _c| a.atanh()),
        M::Radians => each!(|a, _b, _c| a.to_radians()),
        M::Degrees => each!(|a, _b, _c| a.to_degrees()),
        M::Ceil => each!(|a, _b, _c| a.ceil()),
        M::Floor => each!(|a, _b, _c| a.floor()),
        M::Round => each!(|a, _b, _c| a.round_ties_even()),
        M::Fract => each!(|a, _b, _c| a - a.floor()),
        M::Trunc => each!(|a, _b, _c| a.trunc()),
        M::Exp => each!(|a, _b, _c| a.exp()),
        M::Exp2 => each!(|a, _b, _c| a.exp2()),
        M::Log => each!(|a, _b, _c| a.ln()),
        M::Log2 => each!(|a, _b, _c| a.log2()),
        M::Pow => each!(|a, b, _c| a.powf(b)),
        M::Sign => each!(|a, _b, _c| if a > 0.0 { 1.0 } else if a < 0.0 { -1.0 } else { 0.0 }),
        M::Fma => each!(|a, b, c| a * b + c),
        M::Mix => each!(|a, b, c| a * (1.0 - c) + b * c),
        M::Step => each!(|a, b, _c| (b >= a) as u32 as f32),
        M::SmoothStep => each!(|a, b, c| { let t = ((c - a) / (b - a)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }),
        M::Sqrt => each!(|a, _b, _c| a.sqrt()),
        M::InverseSqrt => each!(|a, _b, _c| 1.0 / a.sqrt()),
        _ => return None,
    })
}

/// Functions of whole vectors.
fn whole(m: M) -> bool {
    matches!(m, M::Dot | M::Cross | M::Distance | M::Length | M::Normalize | M::FaceForward | M::Reflect | M::Refract | M::Transpose | M::Determinant)
}

fn vectors(fun: M, a: &[[f32; N]], b: &[[f32; N]], c: &Lane, rows: usize) -> Option<Vec<[f32; N]>> {
    let dot = |a: &[[f32; N]], b: &[[f32; N]]| -> [f32; N] { std::array::from_fn(|l| a.iter().zip(b).map(|(a, b)| a[l] * b[l]).sum()) };
    let zip = |a: &[[f32; N]], b: &[[f32; N]], op: &dyn Fn(usize, f32, f32) -> f32| -> Vec<[f32; N]> {
        a.iter().zip(b).map(|(a, b)| std::array::from_fn(|l| op(l, a[l], b[l]))).collect()
    };
    Some(match fun {
        M::Dot => vec![dot(a, b)],
        M::Length => vec![dot(a, a).map(f32::sqrt)],
        M::Distance => {
            let d = zip(a, b, &|_, a, b| a - b);
            vec![dot(&d, &d).map(f32::sqrt)]
        }
        M::Normalize => {
            let n = dot(a, a).map(f32::sqrt);
            zip(a, a, &|l, a, _| a / n[l])
        }
        M::Cross => [(1, 2), (2, 0), (0, 1)].map(|(i, j)| std::array::from_fn(|l| a[i][l] * b[j][l] - a[j][l] * b[i][l])).to_vec(),
        M::Reflect => {
            let d = dot(a, b);
            zip(a, b, &|l, a, b| a - 2.0 * d[l] * b)
        }
        M::Refract => {
            let d = dot(a, b);
            zip(a, b, &|l, a, b| {
                let n = f(c[l]);
                let k = 1.0 - n * n * (1.0 - d[l] * d[l]);
                if k < 0.0 { 0.0 } else { n * a - (n * d[l] + k.sqrt()) * b }
            })
        }
        M::Transpose => (0..a.len()).map(|i| { let across = a.len() / rows; a[i % across * rows + i / across] }).collect(),
        M::Determinant if rows == 2 => vec![std::array::from_fn(|l| a[0][l] * a[3][l] - a[2][l] * a[1][l])],
        M::Determinant if rows == 3 => vec![std::array::from_fn(|l| {
            let m = |i: usize| a[i][l];
            m(0) * (m(4) * m(8) - m(7) * m(5)) - m(3) * (m(1) * m(8) - m(7) * m(2)) + m(6) * (m(1) * m(5) - m(4) * m(2))
        })],
        _ => return None,
    })
}

/// More points than this are not worked out, but every second pixel, or every fourth, stands for those next to it.
const MOST: f32 = if cfg!(test) { f32::MAX } else { 300_000.0 };

pub fn program(code: &str) -> Res<Program> {
    let (module, info) = wgsl::module(code)?;
    let m = Machine::new(module, &info).map_err(|e| format!("only a GPU can draw this shader: {e}"))?;
    thread_local!(static MEMORY: RefCell<(usize, Vec<Lane>)> = const { RefCell::new((0, vec![])) });
    static NUMBER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(std::sync::Arc::new(move |to, area, q, l, time| {
        MEMORY.with_borrow_mut(|(of, mem)| {
            if std::mem::replace(of, number) != number {
                mem.clone_from(&m.start);
            }
            draw(&m, mem, to, area, q, l, time)
        })
    }))
}

fn draw(m: &Machine, mem: &mut [Lane], to: &Surface, a: Area, q: &ShaderQuad, l: &LayerData, time: f32) {
    let k = l.m[0] * l.m[3] - l.m[1] * l.m[2];
    let grown = l.m[0].hypot(l.m[1]);
    let size = q.rect[2] * q.rect[3] * k.abs();
    let step = [1, 2, 4].into_iter().find(|s| size / (s * s) as f32 <= MOST).unwrap_or(8);
    let mut input = [[0; N]; 41];
    // As in quad.vert, in the order of `HayaiIn`.
    let c = &l.clip;
    let same = [
        &[q.rect[2] / q.scale, q.rect[3] / q.scale, q.scale, time][..], &q.params, &q.radii, &c.rect, &[c.turn[0], c.turn[1], c.radius, c.smoothing], &[l.opacity, q.smoothing, grown],
    ];
    input[6..].iter_mut().zip(same.into_iter().flatten()).for_each(|(i, v)| *i = [v.to_bits(); N]);
    let first = [a[0].div_euclid(step) * step, a[1].div_euclid(step) * step];
    for y in (first[1]..a[3]).step_by(2 * step as usize) {
        for x in (first[0]..a[2]).step_by(ACROSS * step as usize) {
            for i in 0..N {
                let (px, py) = (x + (i % ACROSS) as i32 * step, y + (i / ACROSS) as i32 * step);
                let (sx, sy) = (px as f32 + step as f32 / 2.0, py as f32 + step as f32 / 2.0);
                let (dx, dy) = (sx - l.t[0], sy - l.t[1]);
                let at = [(l.m[3] * dx - l.m[2] * dy) / k - q.rect[0], (l.m[0] * dy - l.m[1] * dx) / k - q.rect[1]];
                (input[0][i], input[1][i]) = (sx.to_bits(), sy.to_bits());
                (input[4][i], input[5][i]) = ((at[0] / q.scale).to_bits(), (at[1] / q.scale).to_bits());
            }
            let out = m.run(mem, &input);
            for i in 0..N {
                let c = [out[0][i], out[1][i], out[2][i], out[3][i]].map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
                if c == [0.0; 4] {
                    continue;
                }
                let (px, py) = (x + (i % ACROSS) as i32 * step, y + (i / ACROSS) as i32 * step);
                for y in py.max(a[1])..(py + step).min(a[3]) {
                    let (from, end) = (px.max(a[0]), (px + step).min(a[2]));
                    if from < end {
                        for p in to.row(from, end, y) {
                            let old = [16, 8, 0, 24].map(|s| (*p >> s & 255) as f32);
                            let new = [0, 1, 2, 3].map(|i| (c[i] * 255.0 + old[i] * (1.0 - c[3]) + 0.5) as u32);
                            *p = new[3] << 24 | new[0] << 16 | new[1] << 8 | new[2];
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a shader says 50 pixels from the corner of its box.
    fn colors(code: &str) -> [[f32; N]; 4] {
        let (module, info) = wgsl::module(code).unwrap();
        let m = Machine::new(module, &info).unwrap();
        let mut input = [[0; N]; 41];
        for i in 0..N {
            input[4][i] = (50.0 + (i % ACROSS) as f32).to_bits();
            input[5][i] = (50.0 + (i / ACROSS) as f32).to_bits();
        }
        // Size, scale, time; the first four parameters; opacity and scale of the layer.
        for (i, v) in [(6, 1000.0f32), (7, 1000.0), (8, 1.0), (9, 0.25), (10, 0.5), (11, 3.0), (12, -2.0), (13, 0.125), (38, 1.0), (40, 1.0)] {
            input[i] = [v.to_bits(); N];
        }
        let mut mem = m.start.clone();
        m.run(&mut mem, &input);
        // A second run finds everything as the first did.
        m.run(&mut mem, &input)
    }
    /// The expression has to be this for each of the 64 points.
    fn is(body: &str, want: impl Fn(f32, f32) -> f32) {
        let out = colors(&format!("{body}\nfn pixel(at: vec2f) -> vec4f {{ return vec4f(value(at - 50.0) / 100.0 + 0.5, 0.0, 0.0, 1.0); }}"));
        for i in 0..N {
            let (x, y) = ((i % ACROSS) as f32, (i / ACROSS) as f32);
            let (got, want) = (out[0][i], (want(x, y) / 100.0 + 0.5).clamp(0.0, 1.0));
            // Grain is part of every shader.
            assert!((got - want).abs() < 0.0025, "{body} at {x} {y}: {got} instead of {want}");
        }
    }

    #[test]
    fn values() {
        is("fn value(at: vec2f) -> f32 { return at.x + at.y * 10.0; }", |x, y| x + y * 10.0);
        is("fn value(at: vec2f) -> f32 { return param(1) + param(2) * at.x + time + size.x / 1000.0; }", |x, _| 3.0 - 2.0 * x + 0.25 + 1.0);
        is("fn value(at: vec2f) -> f32 { let m = mat2x2f(1.0, 2.0, 3.0, 4.0); let v = m * at; let w = at * m; return v.x + 0.1 * v.y - w.y; }", |x, y| x + 3.0 * y + 0.1 * (2.0 * x + 4.0 * y) - (3.0 * x + 4.0 * y));
        is("fn value(at: vec2f) -> f32 { let m = mat2x2f(1.0, 2.0, 3.0, 4.0) * mat2x2f(0.0, 1.0, 1.0, 0.0); return m[0].x * 10.0 + transpose(m)[0].y + determinant(m); }", |_, _| 30.0 + 1.0 + 2.0);
        is("fn value(at: vec2f) -> f32 { return cross(vec3f(at, 1.0), vec3f(1.0, 2.0, 0.0)).z + dot(at.yx, vec2f(1.0, 0.5)) + length(vec2f(3.0, 4.0)); }", |x, y| 2.0 * x - y + y + 0.5 * x + 5.0);
        is("fn value(at: vec2f) -> f32 { return mix(1.0, 3.0, time) + smoothstep(0.0, 32.0, at.x) + step(5.0, at.x) + fract(-time) + sign(at.x - 3.0); }", |x, _| {
            let t = (x / 32.0).min(1.0);
            1.5 + t * t * (3.0 - 2.0 * t) + (x >= 5.0) as u32 as f32 + 0.75 + if x > 3.0 { 1.0 } else if x < 3.0 { -1.0 } else { 0.0 }
        });
        is("fn value(at: vec2f) -> f32 { let n = i32(at.x) - 7; let u = u32(at.x); return f32(n / 2 + n % 3) + f32((u << 2u) ^ (u >> 1u)) * 0.1 + f32(max(n, -2)); }", |x, _| {
            let (n, u) = (x as i32 - 7, x as u32);
            (n / 2 + n % 3) as f32 + ((u << 2) ^ (u >> 1)) as f32 * 0.1 + n.max(-2) as f32
        });
        is("fn value(at: vec2f) -> f32 { return dpdx(at.x * at.x) + 3.0 * dpdy(at.y * 2.0) + fwidth(at.x); }", |x, _| ((x as i32 | 1) as f32).powi(2) - ((x as i32 & !1) as f32).powi(2) + 6.0 + 1.0);
        is("fn value(at: vec2f) -> f32 { let c = select(vec2f(1.0), vec2f(2.0), at > vec2f(4.0, 0.0)); return c.x + c.y * 10.0 + select(0.0, 1.0, all(at > vec2f(4.0, 0.0)) || any(at == vec2f(2.0))); }", |x, y| {
            (1 + (x > 4.0) as i32) as f32 + (1 + (y > 0.0) as i32) as f32 * 10.0 + ((x > 4.0 && y > 0.0) || x == 2.0) as i32 as f32
        });
    }

    #[test]
    fn each_pixel_goes_its_own_way() {
        is("fn value(at: vec2f) -> f32 { var s = 0.0; for (var i = 0; i < 100; i++) { if f32(i) > at.x { break; } if i % 2 == 1 { continue; } s += 1.0; } return s; }", |x, _| (x / 2.0).floor() + 1.0);
        is("fn value(at: vec2f) -> f32 { if at.x < 4.0 { return 1.0; } else if at.y > 0.0 { return 2.0; } var x = at.x; while x > 10.0 { x -= 10.0; } return x; }", |x, y| if x < 4.0 { 1.0 } else if y > 0.0 { 2.0 } else if x <= 10.0 { x } else { (x - 1.0) % 10.0 + 1.0 });
        is("fn value(at: vec2f) -> f32 { var r = 0.0; switch i32(at.x) { case 0, 1: { r = 5.0; } case 2: { if at.y > 0.0 { break; } r = 6.0; } default: { r = 7.0; } } return r; }", |x, y| match (x as i32, y > 0.0) { (0 | 1, _) => 5.0, (2, true) => 0.0, (2, _) => 6.0, _ => 7.0 });
        is("fn value(at: vec2f) -> f32 { var n = 0.0; loop { n += 1.0; continuing { n += 0.5; break if n > at.x; } } return n; }", |x, _| (((x / 1.5).floor() + 1.0) * 1.5).max(1.5));
        // A loop in a loop, left by return.
        is("fn value(at: vec2f) -> f32 { for (var i = 0; i < 6; i++) { for (var j = 0; j < 6; j++) { if f32(i * 6 + j) == at.x { return f32(i * 10 + j); } } } return -1.0; }", |x, _| (x / 6.0).floor() * 10.0 + x % 6.0);
    }

    #[test]
    fn memory() {
        is("struct S { a: f32, b: vec2f, c: array<f32, 3> }
            var<private> kept: f32 = 4.0;
            fn grow(p: ptr<function, f32>, by: f32) { *p += by; }
            fn value(at: vec2f) -> f32 {
                var s = S(1.0, vec2f(2.0, 3.0), array(4.0, 5.0, 6.0));
                let i = u32(at.x) % 3u;
                s.c[i] += 10.0; s.b[u32(at.y)] = 7.0; grow(&s.a, at.x); kept += 1.0;
                return s.a + s.b.x + s.b.y + s.c[0] + s.c[i] * 0.5 + kept;
            }", |x, y| {
            let mut c = [4.0, 5.0, 6.0];
            c[x as usize % 3] += 10.0;
            1.0 + x + 7.0 + if y > 0.0 { 2.0 } else { 3.0 } + c[0] + c[x as usize % 3] * 0.5 + 5.0
        });
        is("const LIST = array<f32, 4>(1.0, 2.0, 4.0, 8.0); fn value(at: vec2f) -> f32 { return LIST[u32(at.x) % 4u] + LIST[2]; }", |x, _| [1.0, 2.0, 4.0, 8.0][x as usize % 4] + 4.0);
        // Too far is the last one.
        is("fn value(at: vec2f) -> f32 { var l = array<f32, 3>(1.0, 2.0, 3.0); return l[u32(at.x)]; }", |x, _| x.min(2.0) + 1.0);
    }

    #[test]
    fn ends_and_refuses() {
        let out = colors("fn pixel(at: vec2f) -> vec4f { if at.x < 58.0 { discard; } return vec4f(1.0); }");
        assert!(out[3][..8].iter().all(|v| *v == 0.0) && out[3][8] == 1.0);
        colors("fn pixel(at: vec2f) -> vec4f { var x = 0.0; while at.x >= 0.0 { x += 1.0; } return vec4f(x); }");
        assert!(program("@group(0) @binding(0) var<uniform> x: vec4f; fn pixel(at: vec2f) -> vec4f { return x; }").is_err());
        assert!(program("fn pixel(at: vec2f) -> vec4f { return vec4f(unpack2x16float(3u), 0.0, 1.0); }").err().unwrap().contains("only a GPU"));
    }
}
