//! Minimal column-major 4x4 matrix math and frustum culling (no dependencies).
pub type Mat4 = [f32; 16];

pub fn identity() -> Mat4 {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut o = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

pub fn perspective(fovy_rad: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fovy_rad / 2.0).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect;
    m[5] = f;
    m[10] = (far + near) / (near - far);
    m[11] = -1.0;
    m[14] = 2.0 * far * near / (near - far);
    m
}

/// Screen position of world point `p` under `mvp`, in normalised device coordinates
/// (-1..1, +y up); `None` behind the camera.
pub fn project(mvp: &Mat4, p: [f32; 3]) -> Option<[f32; 2]> {
    let c = |r: usize| mvp[r] * p[0] + mvp[4 + r] * p[1] + mvp[8 + r] * p[2] + mvp[12 + r];
    let w = c(3);
    (w > 1e-3).then(|| [c(0) / w, c(1) / w])
}

fn norm(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn look_dir(eye: [f32; 3], dir: [f32; 3]) -> Mat4 {
    look_dir_up(eye, dir, [0.0, 1.0, 0.0])
}

/// [`look_dir`] with the camera's own up (a cutscene camera's roll; straight up or down views).
pub fn look_dir_up(eye: [f32; 3], dir: [f32; 3], up: [f32; 3]) -> Mat4 {
    let f = norm(dir);
    let s = norm(cross(f, up));
    let u = cross(s, f);
    let mut m = identity();
    m[0] = s[0];
    m[4] = s[1];
    m[8] = s[2];
    m[1] = u[0];
    m[5] = u[1];
    m[9] = u[2];
    m[2] = -f[0];
    m[6] = -f[1];
    m[10] = -f[2];
    m[12] = -dot(s, eye);
    m[13] = -dot(u, eye);
    m[14] = dot(f, eye);
    m
}

/// Unit view direction for yaw/pitch (radians). yaw 0 looks along +Z.
pub fn dir_from_angles(yaw: f32, pitch: f32) -> [f32; 3] {
    [yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()]
}

pub struct Frustum {
    planes: [[f32; 4]; 6],
}

impl Frustum {
    pub fn from_mvp(m: &Mat4) -> Frustum {
        let row = |r: usize| [m[r], m[4 + r], m[8 + r], m[12 + r]];
        let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
        let mut planes = [[0.0; 4]; 6];
        for i in 0..4 {
            planes[0][i] = r3[i] + r0[i];
            planes[1][i] = r3[i] - r0[i];
            planes[2][i] = r3[i] + r1[i];
            planes[3][i] = r3[i] - r1[i];
            planes[4][i] = r3[i] + r2[i];
            planes[5][i] = r3[i] - r2[i];
        }
        for p in &mut planes {
            let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-12);
            for v in p.iter_mut() {
                *v /= l;
            }
        }
        Frustum { planes }
    }

    pub fn intersects_aabb(&self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        self.planes.iter().all(|p| {
            let x = if p[0] >= 0.0 { hi[0] } else { lo[0] };
            let y = if p[1] >= 0.0 { hi[1] } else { lo[1] };
            let z = if p[2] >= 0.0 { hi[2] } else { lo[2] };
            p[0] * x + p[1] * y + p[2] * z + p[3] >= 0.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(m: &Mat4, p: [f32; 3]) -> [f32; 4] {
        [0, 1, 2, 3].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
    }

    #[test]
    fn project_to_screen_and_reject_behind() {
        // Camera at the origin looking down -Z.
        let m = mul(&perspective(1.0, 1.0, 0.1, 100.0), &look_dir([0.0; 3], [0.0, 0.0, -1.0]));
        let c = super::project(&m, [0.0, 0.0, -5.0]).unwrap();
        assert!(c[0].abs() < 1e-5 && c[1].abs() < 1e-5, "{c:?}");
        let up = super::project(&m, [0.0, 1.0, -5.0]).unwrap();
        assert!(up[1] > 0.1 && up[0].abs() < 1e-5, "above the centre: {up:?}");
        assert!(super::project(&m, [0.0, 0.0, 5.0]).is_none(), "behind the camera");
    }

    #[test]
    fn point_ahead_projects_inside_clip() {
        let mvp = mul(&perspective(1.0, 1.0, 0.1, 100.0), &look_dir([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
        let c = project(&mvp, [0.0, 0.0, 10.0]);
        assert!(c[3] > 0.0 && c[0].abs() < 1e-4 && c[2].abs() < c[3]);
        let behind = project(&mvp, [0.0, 0.0, -10.0]);
        assert!(behind[3] < 0.0);
    }

    #[test]
    fn frustum_culls_behind_and_far_side() {
        let mvp = mul(&perspective(1.0, 1.0, 0.1, 100.0), &look_dir([0.0; 3], [0.0, 0.0, 1.0]));
        let f = Frustum::from_mvp(&mvp);
        assert!(f.intersects_aabb([-1.0, -1.0, 9.0], [1.0, 1.0, 11.0]));
        assert!(!f.intersects_aabb([-1.0, -1.0, -11.0], [1.0, 1.0, -9.0]));
        assert!(!f.intersects_aabb([500.0, 0.0, 10.0], [510.0, 1.0, 11.0]));
        assert!(!f.intersects_aabb([-1.0, -1.0, 200.0], [1.0, 1.0, 210.0]));
    }

    #[test]
    fn angles_direction() {
        let d = dir_from_angles(0.0, 0.0);
        assert!((d[2] - 1.0).abs() < 1e-6);
    }
}
