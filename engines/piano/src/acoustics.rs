//! Shared soundboard and listening geometry, in metres from the keyboard.

pub(crate) const AIR_SPEED: f64 = 343.0;
pub(crate) const BOARD_SOURCES: [[f64; 3]; 3] =
    [[-0.31, 1.02, 0.02], [-0.04, 0.66, 0.04], [0.30, 0.35, 0.06]];
pub(crate) const LISTENER_EARS: [[[f64; 3]; 2]; 2] = [
    [[-0.092, -0.61, 0.64], [0.092, -0.61, 0.64]],
    [[2.35, 0.88, 0.54], [2.35, 1.064, 0.54]],
];

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
    (x * x + y * y + z * z).sqrt()
}

/// Remove the same propagation time from every path to a listener.
pub(crate) fn direct_origin(seat: usize) -> f64 {
    LISTENER_EARS[seat]
        .iter()
        .map(|&ear| distance(ear, BOARD_SOURCES[2]))
        .fold(f64::INFINITY, f64::min)
}
