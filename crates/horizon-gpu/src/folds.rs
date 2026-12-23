//! Sums of constants the driver may round wrongly.
//!
//! The driver compiles PTX to the card's code, and computes there what only reads constants. It
//! gets some `add.rn.f32` and `sub.rn.f32` of two constants wrong: when the exact result is halfway
//! between two floats, about one in 25 comes out as the odd neighbour (driver 620.70, RTX 3080,
//! every optimization level but 0). The same operation on a value read from memory is right, and so
//! are products, quotients, conversions and doubles. One such sum in a spline of the amplified
//! terrain moved the density of whole columns by a bit.
//!
//! So the code generator computes its constants itself, and no module is loaded with a sum of two
//! constants that has to be rounded.
use std::collections::HashMap;

/// A PTX instruction: its operation, its destination and its operands.
fn instruction(line: &str) -> Option<(&str, &str, impl Iterator<Item = &str>)> {
    let line = line.trim().strip_suffix(';')?;
    let (operation, operands) = line.split_once(char::is_whitespace)?;
    let mut operands = operands.split(',').map(str::trim);
    let destination = operands.next()?;
    destination
        .starts_with('%')
        .then_some((operation, destination, operands))
}

/// The first binary32 sum or difference of two constants of `ptx` whose exact result is not a
/// float, if there is one.
pub(crate) fn rounded_sum(ptx: &str) -> Option<&str> {
    let mut function = Vec::new();
    for line in ptx.lines() {
        // Registers belong to their function
        if line.contains(".func") || line.contains(".entry") {
            if let found @ Some(_) = rounded_sum_of(&function) {
                return found;
            }
            function.clear();
        }
        if line.contains(".f32") || line.contains(".b32") {
            function.push(line);
        }
    }
    rounded_sum_of(&function)
}

fn rounded_sum_of<'a>(function: &[&'a str]) -> Option<&'a str> {
    // A register written twice holds what the path taken left there: not a constant
    let mut writes: HashMap<&str, u32> = HashMap::new();
    for (_, destination, _) in function.iter().filter_map(|line| instruction(line)) {
        *writes.entry(destination).or_default() += 1;
    }
    let mut constants: HashMap<&str, f32> = HashMap::new();
    // The blocks are in any order: again until nothing new is known
    loop {
        let known = constants.len();
        for &line in function {
            let Some((operation, destination, mut operands)) = instruction(line) else {
                continue;
            };
            let mut operand = || {
                let name = operands.next()?;
                match name.strip_prefix("0f") {
                    Some(bits) => u32::from_str_radix(bits, 16).ok().map(f32::from_bits),
                    None => constants.get(name).copied(),
                }
            };
            let value = match operation {
                "mov.f32" => operand(),
                "neg.f32" => operand().map(|a| -a),
                "abs.f32" => operand().map(f32::abs),
                "mul.rn.f32" => operand().zip(operand()).map(|(a, b)| a * b),
                "div.rn.f32" => operand().zip(operand()).map(|(a, b)| a / b),
                "add.rn.f32" | "sub.rn.f32" => {
                    let Some((a, b)) = operand().zip(operand()) else {
                        continue;
                    };
                    let b = if operation.starts_with("sub") { -b } else { b };
                    let sum = a + b;
                    // Knuth's two-sum: what the rounding left out, exactly
                    let kept = sum - a;
                    let lost = (a - (sum - kept)) + (b - kept);
                    if sum.is_finite() && lost != 0.0 {
                        return Some(line.trim());
                    }
                    Some(sum)
                }
                _ => None,
            };
            if let Some(value) = value
                && writes.get(destination) == Some(&1)
            {
                constants.insert(destination, value);
            }
        }
        if constants.len() == known {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rounded_sum;

    fn function(body: &str) -> String {
        format!(".func f(\n)\n{{\n{body}\n\tret;\n}}\n")
    }

    #[test]
    fn a_sum_of_constants_that_is_rounded_is_found() {
        // 0.07 - (0.3 - 0.07): the difference the driver gives as be23d70b for be23d70c
        let ptx = function(
            "\tmov.f32 \t%f1, 0f3D8F5C29;\n\tmov.f32 \t%f2, 0f3E6B8520;\n\tsub.rn.f32 \t%f3, %f1, %f2;",
        );
        assert_eq!(rounded_sum(&ptx), Some("sub.rn.f32 \t%f3, %f1, %f2;"));
        // The same constants reached through others, in blocks out of order, and as immediates
        let ptx = function(
            "\tadd.rn.f32 \t%f9, %f5, %f4;\n\tneg.f32 \t%f4, %f2;\n\tmul.rn.f32 \t%f5, %f1, 0f3F800000;\n\tmov.f32 \t%f1, 0f3D8F5C29;\n\tmov.f32 \t%f2, 0f3E6B8520;",
        );
        assert_eq!(rounded_sum(&ptx), Some("add.rn.f32 \t%f9, %f5, %f4;"));
    }

    #[test]
    fn what_the_card_computes_or_needs_no_rounding_is_left_alone() {
        for body in [
            // An operand from memory
            "\tld.global.f32 \t%f1, [%rd1];\n\tsub.rn.f32 \t%f3, %f1, 0f3E6B8520;",
            // An exact sum
            "\tmov.f32 \t%f1, 0f3F800000;\n\tadd.rn.f32 \t%f3, %f1, 0f3F000000;",
            // A register two paths write
            "\tmov.f32 \t%f1, 0f3D8F5C29;\n\tmov.f32 \t%f1, 0f3F800000;\n\tsub.rn.f32 \t%f3, %f1, 0f3E6B8520;",
            // Products and doubles
            "\tmul.rn.f32 \t%f3, 0f3D8F5C29, 0f3E6B8520;\n\tsub.rn.f64 \t%fd3, 0d3FB1EB851EB851EC, 0d3FCD70A3D70A3D71;",
        ] {
            assert_eq!(rounded_sum(&function(body)), None, "{body}");
        }
        // A register of another function
        let two = function("\tmov.f32 \t%f1, 0f3D8F5C29;")
            + &function("\tsub.rn.f32 \t%f3, %f1, 0f3E6B8520;");
        assert_eq!(rounded_sum(&two), None);
    }
}
