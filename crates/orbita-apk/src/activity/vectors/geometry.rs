//! Express the device axes in an east, magnetic north, up frame. Inputs
//! remain in device coordinates even when the UI rotates independently.
use super::*;

type Vector = [f64; 3];
pub(super) type Basis = [[f32; 3]; 3];

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross([x, y, z]: Vector, [a, b, c]: Vector) -> Vector {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}

fn unit(v: Vector, minimum: f64) -> Option<Vector> {
    let length = libm::sqrt(dot(v, v));
    if !length.is_finite() || length < minimum {
        return None;
    }
    Some(v.map(|x| x / length))
}

pub(super) fn basis(acceleration: [f32; 3], magnetic: [f32; 3]) -> Option<(Basis, Basis)> {
    let a = acceleration.map(f64::from);
    let m = magnetic.map(f64::from);
    // A free-falling handset has no useful local vertical. A magnetic
    // vector parallel to the vertical provides no horizontal heading.
    let up = unit(a, 0.981)?;
    let east = unit(cross(m, a), 0.1)?;
    let north = cross(up, east);
    let field = unit(m, f64::MIN_POSITIVE)?;
    let cos = dot(field, north) as f32;
    let sin = dot(field, up) as f32;
    let rotation = [east, north, up].map(|v| v.map(|x| x as f32));
    let dip = [[1., 0., 0.], [0., cos, sin], [0., -sin, cos]];
    Some((rotation, dip))
}

pub(super) fn stride(n: usize) -> Result<usize> {
    match n {
        9 => Ok(3),
        16 => Ok(4),
        _ => Err(Bad),
    }
}

pub(super) fn write(out: &mut [f32], matrix: Basis) -> Result<()> {
    let step = stride(out.len())?;
    if step == 4 {
        out.fill(0.);
        out[15] = 1.;
    }
    for (row, values) in matrix.iter().enumerate() {
        out[row * step..row * step + 3].copy_from_slice(values);
    }
    Ok(())
}

pub(super) fn angles(matrix: &[f32]) -> Result<[f32; 3]> {
    let step = stride(matrix.len())?;
    let up = 2 * step;
    Ok([
        libm::atan2f(matrix[1], matrix[step + 1]),
        libm::asinf(-matrix[up + 1]),
        libm::atan2f(-matrix[up], matrix[up + 2]),
    ])
}

pub(super) fn inclination(matrix: &[f32]) -> Result<f32> {
    let step = stride(matrix.len())?;
    Ok(libm::atan2f(matrix[step + 2], matrix[step + 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn east_north_up_heading_and_inclination_match_in_3x3_and_4x4_storage() {
        for (field, heading, dip) in [
            ([0., 40., 0.], 0., 0.),
            ([-30., 0., 30.], 90., 45.),
            ([0., -42., -42.], 180., -45.),
            ([10., 0., 0.], -90., 0.),
        ] {
            let (rotation, inclination_matrix) = basis([0., 0., 9.81], field).unwrap();
            for n in [9, 16] {
                let mut buf = [f32::NAN; 16];
                let out = &mut buf[..n];
                write(out, rotation).unwrap();
                let [azimuth, pitch, roll] = angles(out).unwrap().map(f32::to_degrees);
                // Due south, atan2 returns ±180° according to the sign of zero.
                let delta = (azimuth - heading).abs();
                assert!(delta < 0.0001 || (360. - delta).abs() < 0.0001);
                assert!(pitch.abs() < 0.0001 && roll.abs() < 0.0001);
                write(out, inclination_matrix).unwrap();
                assert!((inclination(out).unwrap().to_degrees() - dip).abs() < 0.0001);
                if n == 16 {
                    for i in [3, 7, 11, 12, 13, 14] {
                        assert_eq!(out[i], 0.);
                    }
                    assert_eq!(out[15], 1.);
                }
            }
        }
    }

    #[test]
    fn motion_and_degenerate_or_missing_axes_are_not_synthetic_north() {
        let (rotation, _) = basis([0., 9.81, 0.], [0., 0., -36.]).unwrap();
        let mut matrix = [0.; 9];
        write(&mut matrix, rotation).unwrap();
        assert_eq!(angles(&matrix).unwrap()[1].to_degrees(), -90.);
        assert!(basis([0., 0., 0.5], [5., 0., 20.]).is_none());
        assert!(basis([0., 0., 10.], [0., 0., 30.]).is_none());
        assert!(basis([0., 0., 10.], [f32::NAN, 0., 0.]).is_none());
        assert!(basis([0., 0., f32::INFINITY], [20., 0., 0.]).is_none());
        for n in [0, 3, 8, 10, 15, 17] {
            assert!(angles(&[1.; 17][..n]).is_err());
            assert!(inclination(&[1.; 17][..n]).is_err());
        }
    }
}
