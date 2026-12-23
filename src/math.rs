//! Just enough vector, quaternion and matrix maths for a turning cube.

pub type Vec3 = [f32; 3];
/// Row-major 3x3 matrix.
pub type Mat3 = [Vec3; 3];

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}
pub fn scale(a: Vec3, k: f32) -> Vec3 {
    a.map(|x| x * k)
}
pub fn transform(m: &Mat3, v: Vec3) -> Vec3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}
pub fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|i| std::array::from_fn(|j| a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j]))
}
/// The matrix that does `w x v`.
pub fn skew(w: Vec3) -> Mat3 {
    [[0.0, -w[2], w[1]], [w[2], 0.0, -w[0]], [-w[1], w[0], 0.0]]
}

/// A rotation. For the cube it takes cube axes to room axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub v: Vec3,
    pub w: f32,
}

impl Quat {
    pub const IDENTITY: Self = Self { v: [0.0; 3], w: 1.0 };

    /// Turn about the direction of `r` by the length of `r`, in radians.
    pub fn turn(r: Vec3) -> Self {
        let a = length(r);
        if a < 1e-9 {
            return Self::IDENTITY;
        }
        Self { v: scale(r, (a / 2.0).sin() / a), w: (a / 2.0).cos() }
    }

    /// The opposite of [`Quat::turn`], taking the short way round.
    pub fn to_turn(self) -> Vec3 {
        let q = if self.w < 0.0 { self.negated() } else { self };
        let s = length(q.v);
        if s < 1e-7 { [0.0; 3] } else { scale(q.v, 2.0 * s.atan2(q.w) / s) }
    }

    fn negated(self) -> Self {
        Self { v: scale(self.v, -1.0), w: -self.w }
    }

    pub fn conj(self) -> Self {
        Self { v: scale(self.v, -1.0), w: self.w }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, b: Self) -> Self {
        let (p, q) = (self.v, b.v);
        Self {
            v: [
                self.w * q[0] + p[0] * b.w + p[1] * q[2] - p[2] * q[1],
                self.w * q[1] - p[0] * q[2] + p[1] * b.w + p[2] * q[0],
                self.w * q[2] + p[0] * q[1] - p[1] * q[0] + p[2] * b.w,
            ],
            w: self.w * b.w - dot(p, q),
        }
    }

    pub fn unit(self) -> Self {
        let l = (dot(self.v, self.v) + self.w * self.w).sqrt();
        Self { v: scale(self.v, 1.0 / l), w: self.w / l }
    }

    pub fn to_mat(self) -> Mat3 {
        let ([x, y, z], w) = (self.v, self.w);
        [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
            [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
            [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
        ]
    }

    /// Part of the way from `self` to `to`, for small differences.
    pub fn blend(self, to: Self, t: f32) -> Self {
        self.mul(Self::turn(scale(self.conj().mul(to).to_turn(), t))).unit()
    }

    pub fn rotate(self, v: Vec3) -> Vec3 {
        transform(&self.to_mat(), v)
    }
}

/// Small, fast random numbers (xorshift); quality hardly matters for jitter.
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9) | 1)
    }
    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }
    /// A point in a ball of radius 1.
    pub fn in_ball(&mut self) -> Vec3 {
        loop {
            let r = [self.around(), self.around(), self.around()].map(|x| x * 2.0);
            if dot(r, r) < 1.0 {
                return r;
            }
        }
    }
    /// Uniform in -0.5..0.5.
    pub fn around(&mut self) -> f32 {
        self.unit() - 0.5
    }
}
