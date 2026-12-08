//! 三维量与 4×4 变换。SolidCraft 的 `transform` 按列优先存放，平移在最后一列。

use serde::{Deserialize, Serialize};

/// 世界坐标中的点或向量。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn scale(self, k: f64) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }

    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub fn norm(self) -> f64 {
        self.dot(self).sqrt()
    }

    /// 按长度归一；长度为零时返回 `None`，由调用方判为非法输入。
    pub fn unit(self) -> Option<Self> {
        let n = self.norm();
        (n > 0.0).then(|| self.scale(1.0 / n))
    }
}

impl std::ops::Add for Vec3 {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl std::ops::Sub for Vec3 {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

/// 带方向的轴：过 `origin`、沿 `direction`（单位向量）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Ray {
    /// 与另一轴平行（方向同向或反向都算）。
    pub fn parallel(&self, other: &Self, tol: f64) -> bool {
        self.direction.dot(other.direction).abs() >= 1.0 - tol
    }

    /// 两轴共线：平行，且各自原点到对方轴的垂距都在容差内。
    pub fn coincident(&self, other: &Self, angle_tol: f64, dist_tol: f64) -> bool {
        self.parallel(other, angle_tol)
            && axis_distance(self, other.origin) <= dist_tol
            && axis_distance(other, self.origin) <= dist_tol
    }

    /// 沿轴移动 `t` 后的点。
    pub fn at(&self, t: f64) -> Vec3 {
        self.origin + self.direction.scale(t)
    }
}

/// 点到轴的垂距。
pub fn axis_distance(axis: &Ray, point: Vec3) -> f64 {
    (point - axis.origin).cross(axis.direction).norm()
}

/// 三个分量都有限时构造向量。
pub(crate) fn finite(v: [f64; 3]) -> Option<Vec3> {
    v.iter()
        .all(|c| c.is_finite())
        .then(|| Vec3::new(v[0], v[1], v[2]))
}

/// 4×4 刚体变换，`m[col][row]`，平移在第 3 列。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xf3(pub [[f64; 4]; 4]);

impl Xf3 {
    pub const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// 变换一个点（含平移）。
    pub fn point(&self, p: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
            m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
            m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
        )
    }

    /// 变换一个方向（不含平移）。
    pub fn direction(&self, d: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0][0] * d.x + m[1][0] * d.y + m[2][0] * d.z,
            m[0][1] * d.x + m[1][1] * d.y + m[2][1] * d.z,
            m[0][2] * d.x + m[1][2] * d.y + m[2][2] * d.z,
        )
    }

    /// 先应用 `inner`，再应用 `self`（矩阵乘法 `self * inner`）。
    pub fn then(&self, inner: &Self) -> Self {
        let mut out = [[0.0f64; 4]; 4];
        for (col, out_col) in out.iter_mut().enumerate() {
            for (row, cell) in out_col.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[k][row] * inner.0[col][k]).sum();
            }
        }
        Self(out)
    }

    /// 逆变换（末行视为 `0 0 0 1`）；线性部分奇异或含非有限值时为空。
    pub fn inverse(&self) -> Option<Self> {
        let m = &self.0;
        // a(r, c) = m[c][r]
        let a = |r: usize, c: usize| m[c][r];
        let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1))
            - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
            + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let inv = [
            [
                (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) / det,
                (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) / det,
                (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) / det,
            ],
            [
                (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) / det,
                (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) / det,
                (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) / det,
            ],
            [
                (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) / det,
                (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) / det,
                (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) / det,
            ],
        ];
        let t = [m[3][0], m[3][1], m[3][2]];
        let mut out = [[0.0f64; 4]; 4];
        for r in 0..3 {
            for c in 0..3 {
                out[c][r] = inv[r][c];
            }
            out[3][r] = -(inv[r][0] * t[0] + inv[r][1] * t[1] + inv[r][2] * t[2]);
        }
        out[3][3] = 1.0;
        let inverse = Self(out);
        inverse
            .0
            .iter()
            .flatten()
            .all(|v| v.is_finite())
            .then_some(inverse)
    }
}
