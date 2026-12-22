//! Uploaded effect programs: small bytecode, compiled by a host from an
//! RGB Studio effect, that gives each LED a colour from its place on the
//! board and the time. The Custom effect runs the loaded one.
//!
//! A program is validated once, when it is loaded ([`Program::load`]); after
//! that every operand and jump is known to be in range, and evaluation only
//! has to bound the stack and the number of instructions per LED.
//!
//! Format v1, little-endian:
//!
//! | offset | field |
//! |---|---|
//! | 0 | magic `RKFX` |
//! | 4 | version, `1` |
//! | 5 | constant count |
//! | 6 | local count, at most [`MAX_LOCALS`] |
//! | 7 | reserved, `0` |
//! | 8 | loop length in ms as `u32`, `0` when it does not loop |
//! | 12 | code length as `u16` |
//! | 14 | constants, `f32` each, then the code |

/// Largest program, header included.
pub const PROGRAM_MAX: usize = 1024;
/// Most locals a program may declare.
pub const MAX_LOCALS: usize = 64;
/// Deepest the evaluation stack may grow.
pub const STACK_DEPTH: usize = 32;
/// Instructions one LED may take; a program past it leaves the LED unlit.
pub const BUDGET: u32 = 4096;

const MAGIC: &[u8; 4] = b"RKFX";
const VERSION: u8 = 1;
const HEADER: usize = 14;
/// Inputs: `nx`, `ny`, `t`.
const INPUTS: u8 = 3;

pub mod op {
    pub const HALT: u8 = 0x00;
    pub const CONST: u8 = 0x01;
    pub const LOAD: u8 = 0x02;
    pub const STORE: u8 = 0x03;
    pub const INPUT: u8 = 0x04;
    pub const DUP: u8 = 0x05;
    pub const POP: u8 = 0x06;
    pub const ADD: u8 = 0x10;
    pub const SUB: u8 = 0x11;
    pub const MUL: u8 = 0x12;
    pub const DIV: u8 = 0x13;
    pub const MOD: u8 = 0x14;
    pub const NEG: u8 = 0x15;
    pub const LT: u8 = 0x18;
    pub const LE: u8 = 0x19;
    pub const GT: u8 = 0x1A;
    pub const GE: u8 = 0x1B;
    pub const EQ: u8 = 0x1C;
    pub const NE: u8 = 0x1D;
    pub const NOT: u8 = 0x1E;
    pub const SIN: u8 = 0x20;
    pub const COS: u8 = 0x21;
    pub const TAN: u8 = 0x22;
    pub const ASIN: u8 = 0x23;
    pub const ACOS: u8 = 0x24;
    pub const ATAN: u8 = 0x25;
    pub const ATAN2: u8 = 0x26;
    pub const SQRT: u8 = 0x27;
    pub const POW: u8 = 0x28;
    pub const EXP: u8 = 0x29;
    pub const LOG: u8 = 0x2A;
    pub const ABS: u8 = 0x2B;
    pub const FLOOR: u8 = 0x2C;
    pub const CEIL: u8 = 0x2D;
    pub const ROUND: u8 = 0x2E;
    pub const TRUNC: u8 = 0x2F;
    pub const SIGN: u8 = 0x30;
    pub const MIN: u8 = 0x31;
    pub const MAX: u8 = 0x32;
    pub const JMP: u8 = 0x40;
    pub const JZ: u8 = 0x41;
    pub const JNZ: u8 = 0x42;
    pub const RET_RGBA: u8 = 0x50;
    pub const RET_HSLA: u8 = 0x51;
}

/// Why a program was refused.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ProgramError {
    /// Not a v1 program, or its sizes disagree with its length.
    Header,
    /// Longer than [`PROGRAM_MAX`] or declaring too many locals.
    TooLarge,
    /// An unknown opcode, or one whose operand runs past the code, at `at`.
    Opcode { at: u16 },
    /// A constant, local or input index out of range at `at`.
    Operand { at: u16 },
    /// A jump at `at` lands outside the code or inside an instruction.
    Jump { at: u16 },
}

/// One colour a program returned: channels 0–255 and opacity 0–1.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// A validated program, held in a fixed buffer.
#[derive(Clone, Debug)]
pub struct Program {
    bytes: [u8; PROGRAM_MAX],
    len: u16,
    loop_ms: u32,
    code_start: u16,
}

fn operand_len(opcode: u8) -> Option<usize> {
    use op::*;
    Some(match opcode {
        CONST | LOAD | STORE | INPUT => 1,
        JMP | JZ | JNZ => 2,
        HALT | DUP | POP | ADD | SUB | MUL | DIV | MOD | NEG | LT | LE | GT | GE | EQ | NE
        | NOT => 0,
        SIN | COS | TAN | ASIN | ACOS | ATAN | ATAN2 | SQRT | POW | EXP | LOG | ABS | FLOOR => 0,
        CEIL | ROUND | TRUNC | SIGN | MIN | MAX | RET_RGBA | RET_HSLA => 0,
        _ => return None,
    })
}

fn jump_target(code: &[u8], at: usize) -> isize {
    let offset = i16::from_le_bytes([code[at + 1], code[at + 2]]);
    (at + 3) as isize + offset as isize
}

impl Program {
    /// Validate `bytes` and keep a copy.
    pub fn load(bytes: &[u8]) -> Result<Self, ProgramError> {
        if bytes.len() > PROGRAM_MAX {
            return Err(ProgramError::TooLarge);
        }
        if bytes.len() < HEADER || &bytes[0..4] != MAGIC || bytes[4] != VERSION || bytes[7] != 0 {
            return Err(ProgramError::Header);
        }
        let consts = bytes[5];
        let locals = bytes[6];
        if locals as usize > MAX_LOCALS {
            return Err(ProgramError::TooLarge);
        }
        let loop_ms = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let code_len = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
        let code_start = HEADER + consts as usize * 4;
        if code_start + code_len != bytes.len() {
            return Err(ProgramError::Header);
        }
        let code = &bytes[code_start..];

        // Instruction boundaries, so jumps can be checked against them.
        let mut starts = [0u32; PROGRAM_MAX / 32];
        let mut at = 0;
        while at < code.len() {
            let opcode = code[at];
            let len = operand_len(opcode).ok_or(ProgramError::Opcode { at: at as u16 })?;
            if at + len >= code.len() {
                return Err(ProgramError::Opcode { at: at as u16 });
            }
            let operand = code.get(at + 1).copied().unwrap_or(0);
            let bad = match opcode {
                op::CONST => operand >= consts,
                op::LOAD | op::STORE => operand >= locals,
                op::INPUT => operand >= INPUTS,
                _ => false,
            };
            if bad {
                return Err(ProgramError::Operand { at: at as u16 });
            }
            starts[at / 32] |= 1 << (at % 32);
            at += 1 + len;
        }
        let mut at = 0;
        while at < code.len() {
            let opcode = code[at];
            if matches!(opcode, op::JMP | op::JZ | op::JNZ) {
                let target = jump_target(code, at);
                // Landing exactly on the end is allowed: it leaves the LED unlit.
                let inside = target >= 0
                    && (target as usize == code.len()
                        || ((target as usize) < code.len()
                            && starts[target as usize / 32] & (1 << (target as usize % 32)) != 0));
                if !inside {
                    return Err(ProgramError::Jump { at: at as u16 });
                }
            }
            at += 1 + operand_len(opcode).unwrap_or(0);
        }

        let mut program = Self {
            bytes: [0; PROGRAM_MAX],
            len: bytes.len() as u16,
            loop_ms,
            code_start: code_start as u16,
        };
        program.bytes[..bytes.len()].copy_from_slice(bytes);
        Ok(program)
    }

    /// The program as it was loaded.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    /// How long the effect takes to repeat, in ms; `0` when it does not loop.
    pub const fn loop_ms(&self) -> u32 {
        self.loop_ms
    }

    fn constant(&self, index: u8) -> f32 {
        let at = HEADER + index as usize * 4;
        f32::from_le_bytes([
            self.bytes[at],
            self.bytes[at + 1],
            self.bytes[at + 2],
            self.bytes[at + 3],
        ])
    }

    /// The program's colour for an LED at (`nx`, `ny`), 0–1 across and down
    /// the board, at `t` seconds; `None` leaves it unlit.
    pub fn eval(&self, nx: f32, ny: f32, t: f32) -> Option<Rgba> {
        let code = &self.bytes[self.code_start as usize..self.len as usize];
        let inputs = [nx, ny, t];
        let mut locals = [0f32; MAX_LOCALS];
        let mut stack = Stack {
            values: [0f32; STACK_DEPTH],
            depth: 0,
        };
        let mut pc = 0usize;
        let mut budget = BUDGET;
        while pc < code.len() {
            budget = budget.checked_sub(1)?;
            let opcode = code[pc];
            let operand = code.get(pc + 1).copied().unwrap_or(0);
            pc += 1 + operand_len(opcode).unwrap_or(0);
            match opcode {
                op::HALT => return None,
                op::CONST => stack.push(self.constant(operand))?,
                op::LOAD => stack.push(locals[operand as usize])?,
                op::STORE => locals[operand as usize] = stack.pop()?,
                op::INPUT => stack.push(inputs[operand as usize])?,
                op::DUP => {
                    let a = stack.pop()?;
                    stack.push(a)?;
                    stack.push(a)?;
                }
                op::POP => {
                    stack.pop()?;
                }
                op::JMP => pc = jump_target(code, pc - 3) as usize,
                op::JZ | op::JNZ => {
                    if truth(stack.pop()?) == (opcode == op::JNZ) {
                        pc = jump_target(code, pc - 3) as usize;
                    }
                }
                op::RET_RGBA | op::RET_HSLA => {
                    let a = stack.pop()?;
                    let z = stack.pop()?;
                    let y = stack.pop()?;
                    let x = stack.pop()?;
                    let (r, g, b) = if opcode == op::RET_HSLA {
                        hsl_to_rgb(x, y, z)?
                    } else {
                        (x, y, z)
                    };
                    return color(r, g, b, a);
                }
                op::ADD..=op::MOD | op::LT..=op::NE | op::ATAN2 | op::POW | op::MIN | op::MAX => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    stack.push(binary(opcode, a, b))?;
                }
                _ => {
                    let a = stack.pop()?;
                    stack.push(unary(opcode, a))?;
                }
            }
        }
        None
    }
}

struct Stack {
    values: [f32; STACK_DEPTH],
    depth: usize,
}

impl Stack {
    fn push(&mut self, value: f32) -> Option<()> {
        *self.values.get_mut(self.depth)? = value;
        self.depth += 1;
        Some(())
    }

    fn pop(&mut self) -> Option<f32> {
        self.depth = self.depth.checked_sub(1)?;
        Some(self.values[self.depth])
    }
}

fn truth(value: f32) -> bool {
    value != 0.0 && !value.is_nan()
}

fn flag(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

#[inline(never)]
fn binary(opcode: u8, a: f32, b: f32) -> f32 {
    match opcode {
        op::ADD => a + b,
        op::SUB => a - b,
        op::MUL => a * b,
        op::DIV => a / b,
        op::MOD => libm::fmodf(a, b),
        op::LT => flag(a < b),
        op::LE => flag(a <= b),
        op::GT => flag(a > b),
        op::GE => flag(a >= b),
        op::EQ => flag(a == b),
        op::NE => flag(a != b),
        op::ATAN2 => libm::atan2f(a, b),
        op::POW => pow(a, b),
        op::MIN if a.is_nan() || b.is_nan() => f32::NAN,
        op::MIN => {
            if a < b {
                a
            } else {
                b
            }
        }
        op::MAX if a.is_nan() || b.is_nan() => f32::NAN,
        _ => {
            if a > b {
                a
            } else {
                b
            }
        }
    }
}

/// Every one-operand opcode; validation leaves no other opcode for here.
#[inline(never)]
fn unary(opcode: u8, a: f32) -> f32 {
    match opcode {
        op::NEG => -a,
        op::NOT => flag(!truth(a)),
        op::SIN => libm::sinf(a),
        op::COS => libm::cosf(a),
        op::TAN => libm::tanf(a),
        op::ASIN => libm::asinf(a),
        op::ACOS => libm::acosf(a),
        op::ATAN => libm::atanf(a),
        op::SQRT => libm::sqrtf(a),
        op::EXP => libm::expf(a),
        op::LOG => libm::logf(a),
        op::ABS => libm::fabsf(a),
        op::FLOOR => libm::floorf(a),
        op::CEIL => libm::ceilf(a),
        op::ROUND => libm::floorf(a + 0.5),
        op::TRUNC => libm::truncf(a),
        _ => {
            if a > 0.0 {
                1.0
            } else if a < 0.0 {
                -1.0
            } else {
                a
            }
        }
    }
}

/// `a` to the power `b` as JavaScript has it: C's `pow` answers 1 for a
/// base of 1 whatever the exponent, JavaScript NaN for a NaN exponent.
fn pow(a: f32, b: f32) -> f32 {
    if b.is_nan() {
        return f32::NAN;
    }
    libm::powf(a, b)
}

fn clamp(value: f32, min: f32, max: f32) -> f32 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

fn color(r: f32, g: f32, b: f32, a: f32) -> Option<Rgba> {
    if r.is_nan() || g.is_nan() || b.is_nan() || a.is_nan() {
        return None;
    }
    Some(Rgba {
        r: clamp(r, 0.0, 255.0),
        g: clamp(g, 0.0, 255.0),
        b: clamp(b, 0.0, 255.0),
        a: clamp(a, 0.0, 1.0),
    })
}

/// CSS `hsl()` with `s` and `l` in percent, as RGB Studio reads it.
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Option<(f32, f32, f32)> {
    if h.is_nan() || s.is_nan() || l.is_nan() {
        return None;
    }
    let h = ((h % 360.0) + 360.0) % 360.0;
    let s = clamp(s, 0.0, 100.0) / 100.0;
    let l = clamp(l, 0.0, 100.0) / 100.0;
    let c = (1.0 - libm::fabsf(2.0 * l - 1.0)) * s;
    let x = c * (1.0 - libm::fabsf((h / 60.0) % 2.0 - 1.0));
    let m = l - c / 2.0;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    Some(((r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0))
}

/// CRC-32 (IEEE, as zlib computes it), which hosts and halves use to tell
/// programs apart.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The time a program sees, in seconds: the animation clock scaled by the
/// effect speed (`128` is real time), wrapped at about an hour on a whole
/// number of the program's loops so the wrap is seamless.
pub fn program_time(timer_ms: u32, speed: u8, loop_ms: u32) -> f32 {
    const HOUR_MS: u64 = 3_600_000;
    let scaled = timer_ms as u64 * speed as u64 / 128;
    let wrap = if loop_ms == 0 {
        HOUR_MS
    } else {
        loop_ms as u64 * (HOUR_MS / loop_ms as u64).max(1)
    };
    (scaled % wrap) as f32 / 1000.0
}

/// Run the program for every LED of `layout`, handing each colour to `each`;
/// an LED the program leaves unlit gets nothing. Places are measured as
/// RGB Studio does: 0–1 across the board's width and down its height.
pub fn render<L: crate::layout::LedLayout>(
    program: &Program,
    layout: &L,
    timer_ms: u32,
    speed: u8,
    mut each: impl FnMut(usize, Rgba),
) {
    let (mut max_x, mut max_y) = (0u8, 0u8);
    for index in 0..layout.count() {
        let (x, y) = layout.position(index);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let scale = |value: u8, max: u8| {
        if max == 0 {
            0.0
        } else {
            value as f32 / max as f32
        }
    };
    let t = program_time(timer_ms, speed, program.loop_ms());
    for index in 0..layout.count() {
        let (x, y) = layout.position(index);
        if let Some(color) = program.eval(scale(x, max_x), scale(y, max_y), t) {
            each(index, color);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::op::*;
    use super::*;

    /// A program with these constants and code.
    fn program(consts: &[f32], locals: u8, loop_ms: u32, code: &[u8]) -> [u8; PROGRAM_MAX + 1] {
        let mut out = [0u8; PROGRAM_MAX + 1];
        out[0..4].copy_from_slice(MAGIC);
        out[4] = VERSION;
        out[5] = consts.len() as u8;
        out[6] = locals;
        out[8..12].copy_from_slice(&loop_ms.to_le_bytes());
        out[12..14].copy_from_slice(&(code.len() as u16).to_le_bytes());
        let mut at = HEADER;
        for value in consts {
            out[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        out[at..at + code.len()].copy_from_slice(code);
        out[PROGRAM_MAX] = (at + code.len()) as u8;
        out
    }

    pub(crate) fn load(consts: &[f32], locals: u8, code: &[u8]) -> Result<Program, ProgramError> {
        let bytes = program(consts, locals, 0, code);
        let len = HEADER + consts.len() * 4 + code.len();
        Program::load(&bytes[..len])
    }

    #[test]
    fn returns_hsl_and_rgba_colours() {
        // hsl(120, 100%, 50%)
        let green = load(
            &[120.0, 100.0, 50.0, 1.0],
            0,
            &[CONST, 0, CONST, 1, CONST, 2, CONST, 3, RET_HSLA],
        )
        .unwrap();
        let c = green.eval(0.0, 0.0, 0.0).unwrap();
        assert!((c.r - 0.0).abs() < 0.01 && (c.g - 255.0).abs() < 0.01 && c.b.abs() < 0.01);
        // rgba(nx * 255, 300, -5, 2): channels clamp.
        let rgba = load(
            &[255.0, 300.0, -5.0, 2.0],
            0,
            &[
                INPUT, 0, CONST, 0, MUL, CONST, 1, CONST, 2, CONST, 3, RET_RGBA,
            ],
        )
        .unwrap();
        assert_eq!(
            rgba.eval(0.5, 0.0, 0.0),
            Some(Rgba {
                r: 127.5,
                g: 255.0,
                b: 0.0,
                a: 1.0
            })
        );
    }

    #[test]
    fn branches_loops_and_locals_follow_javascript() {
        // let x = 0; while (x < 5) x += 1; return x > 4 ? red : unlit
        #[rustfmt::skip]
        let code = [
            CONST, 0, STORE, 0,                   // x = 0
            LOAD, 0, CONST, 1, LT, JZ, 10, 0,     // while (x < 5)
            LOAD, 0, CONST, 2, ADD, STORE, 0,     //   x += 1
            JMP, 0xEE, 0xFF,                      // back to the test (-18)
            LOAD, 0, CONST, 3, GT, JZ, 9, 0,      // x > 4 ?
            CONST, 4, CONST, 0, CONST, 0, CONST, 2, RET_RGBA,
            HALT,
        ];
        let p = load(&[0.0, 5.0, 1.0, 4.0, 255.0], 1, &code).unwrap();
        assert_eq!(
            p.eval(0.0, 0.0, 0.0),
            Some(Rgba {
                r: 255.0,
                g: 0.0,
                b: 0.0,
                a: 1.0
            })
        );
    }

    #[test]
    fn javascript_remainder_rounding_and_nan() {
        let eval1 = |code: &[u8], consts: &[f32]| {
            load(consts, 0, code)
                .unwrap()
                .eval(0.0, 0.0, 0.0)
                .map(|c| c.r)
        };
        // -7 % 3 = -1 in JavaScript; clamps to 0. 7.5 % 2 = 1.5.
        let rem = [
            CONST, 0, CONST, 1, MOD, CONST, 2, CONST, 2, CONST, 2, RET_RGBA,
        ];
        assert_eq!(eval1(&rem, &[7.5, 2.0, 1.0]), Some(1.5));
        // Math.round(-2.5) = -2: |-2| via abs.
        let round = [CONST, 0, ROUND, ABS, CONST, 1, CONST, 1, CONST, 1, RET_RGBA];
        assert_eq!(eval1(&round, &[-2.5, 1.0]), Some(2.0));
        // x % 0 is NaN, which leaves the LED unlit.
        let nan = [
            CONST, 0, CONST, 1, MOD, CONST, 0, CONST, 0, CONST, 0, RET_RGBA,
        ];
        assert_eq!(eval1(&nan, &[1.0, 0.0]), None);
    }

    #[test]
    fn a_program_that_never_returns_is_stopped() {
        let spin = load(&[], 0, &[JMP, 0xFD, 0xFF]).unwrap();
        assert_eq!(spin.eval(0.0, 0.0, 0.0), None);
        let deep = load(&[1.0], 0, &[CONST, 0, JMP, 0xFB, 0xFF]).unwrap();
        assert_eq!(deep.eval(0.0, 0.0, 0.0), None);
    }

    #[test]
    fn refuses_malformed_programs() {
        assert_eq!(
            load(&[], 0, &[0x7F]).err(),
            Some(ProgramError::Opcode { at: 0 })
        );
        assert_eq!(
            load(&[], 0, &[CONST]).err(),
            Some(ProgramError::Opcode { at: 0 })
        );
        assert_eq!(
            load(&[1.0], 0, &[CONST, 1]).err(),
            Some(ProgramError::Operand { at: 0 })
        );
        assert_eq!(
            load(&[], 1, &[LOAD, 1]).err(),
            Some(ProgramError::Operand { at: 0 })
        );
        assert_eq!(
            load(&[], 0, &[INPUT, 3]).err(),
            Some(ProgramError::Operand { at: 0 })
        );
        // Into the middle of CONST's operand, and past the end.
        assert_eq!(
            load(&[1.0], 0, &[JMP, 1, 0, CONST, 0]).err(),
            Some(ProgramError::Jump { at: 0 })
        );
        assert_eq!(
            load(&[], 0, &[JMP, 1, 0]).err(),
            Some(ProgramError::Jump { at: 0 })
        );
        assert!(load(&[], 0, &[JMP, 0, 0]).is_ok());
        assert_eq!(load(&[], 65, &[HALT]).err(), Some(ProgramError::TooLarge));
        let bytes = program(&[], 0, 0, &[HALT]);
        assert_eq!(
            Program::load(&bytes[..HEADER]).err(),
            Some(ProgramError::Header)
        );
        let mut wrong = bytes;
        wrong[0] = b'X';
        assert_eq!(
            Program::load(&wrong[..HEADER + 1]).err(),
            Some(ProgramError::Header)
        );
    }

    #[test]
    fn crc32_matches_zlib() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn time_follows_speed_and_wraps_on_whole_loops() {
        assert_eq!(program_time(1500, 128, 0), 1.5);
        assert_eq!(program_time(1500, 255, 0), 2.988);
        // 3.5 s loops: an hour holds 1028 of them, so time restarts at 3598 s.
        assert_eq!(program_time(3_598_000, 128, 3500), 0.0);
        assert_eq!(program_time(3_598_500, 128, 3500), 0.5);
    }
}
