//! Orbit camera with perspective/orthographic projection and cursor-centred zoom.

use glam::camera::rh::{proj::directx, view::look_at_mat4};
use glam::{Mat4, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: Vec3,
    /// Radians around +Y; 0 puts the eye on the +Z side looking toward -Z.
    pub yaw: f32,
    /// Radians above the horizon.
    pub pitch: f32,
    pub distance: f32,
    pub ortho: bool,
    pub fov_y: f32,
}

pub const MIN_PITCH: f32 = -80.0f32 * std::f32::consts::PI / 180.0;
pub const MAX_PITCH: f32 = 89.95f32 * std::f32::consts::PI / 180.0;
pub const MIN_DISTANCE: f32 = 0.5;
pub const MAX_DISTANCE: f32 = 200_000.0;

impl Default for Camera {
    fn default() -> Self {
        Self { target: Vec3::ZERO, yaw: 0.6, pitch: 0.55, distance: 1500.0, ortho: false, fov_y: 45f32.to_radians() }
    }
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        -self.offset_dir()
    }
    fn offset_dir(&self) -> Vec3 {
        Vec3::new(self.pitch.cos() * self.yaw.sin(), self.pitch.sin(), self.pitch.cos() * self.yaw.cos())
    }
    pub fn eye(&self) -> Vec3 {
        self.target + self.offset_dir() * self.distance
    }
    pub fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin())
    }
    pub fn up(&self) -> Vec3 {
        self.right().cross(self.forward()).normalize()
    }
    pub fn view(&self) -> Mat4 {
        look_at_mat4(self.eye(), self.target, self.up())
    }
    fn half_height(&self) -> f32 {
        self.distance * (self.fov_y * 0.5).tan()
    }
    /// Reversed-Z projection (near = 1, far = 0) with an infinite far plane in perspective.
    pub fn proj(&self, aspect: f32) -> Mat4 {
        if self.ortho {
            let hh = self.half_height();
            let far = self.distance * 20.0 + 50_000.0;
            directx::orthographic(-hh * aspect, hh * aspect, -hh, hh, far, -far)
        } else {
            directx::perspective_infinite_reverse(self.fov_y, aspect, (self.distance * 0.001).max(0.02))
        }
    }
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.proj(aspect) * self.view()
    }

    /// World-space ray through normalised device coordinates (x right, y up, -1..1).
    pub fn ray(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> (Vec3, Vec3) {
        // Built from the camera basis rather than a matrix inverse, for precision at long range.
        let hh = (self.fov_y * 0.5).tan();
        let (r, u, f) = (self.right(), self.up(), self.forward());
        if self.ortho {
            let off = (r * ndc_x * aspect + u * ndc_y) * hh * self.distance;
            (self.target + off - f * (self.distance * 20.0 + 50_000.0), f)
        } else {
            (self.eye(), (f + (r * ndc_x * aspect + u * ndc_y) * hh).normalize())
        }
    }

    /// Rotates by screen-pixel deltas.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.006;
        self.pitch = (self.pitch + dy * 0.006).clamp(MIN_PITCH, MAX_PITCH);
    }

    /// Moves the target so content follows the cursor; `viewport_h` in pixels.
    pub fn pan(&mut self, dx: f32, dy: f32, viewport_h: f32) {
        let per_px = 2.0 * self.half_height() / viewport_h.max(1.0);
        self.target += (-self.right() * dx + self.up() * dy) * per_px;
    }

    /// Scales the camera about `pivot` (the point under the cursor), which keeps it fixed on screen.
    pub fn zoom_about(&mut self, pivot: Vec3, factor: f32) {
        let new_d = (self.distance * factor).clamp(MIN_DISTANCE, MAX_DISTANCE);
        let f = new_d / self.distance;
        self.target = pivot + (self.target - pivot) * f;
        self.distance = new_d;
    }

    /// Fits an axis-aligned box in view, keeping the current angle.
    pub fn frame(&mut self, min: Vec3, max: Vec3, aspect: f32) {
        let radius = ((max - min) * 0.5).length().max(1.0);
        let hv = self.fov_y * 0.5;
        let half_fov = hv.min((hv.tan() * aspect.max(0.1)).atan());
        self.target = (min + max) * 0.5;
        self.distance = (radius / half_fov.sin() * 1.05).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    /// Straight down, +X to the right and +Z toward the bottom of the screen.
    pub fn top(&mut self) {
        self.yaw = 0.0;
        self.pitch = MAX_PITCH;
    }

    /// Looking toward -Z (from the +Z side), +X to the right.
    pub fn front(&mut self) {
        self.yaw = 0.0;
        self.pitch = 0.0;
    }

    /// Looking toward -X (from the +X side), -Z to the right.
    pub fn side(&mut self) {
        self.yaw = std::f32::consts::FRAC_PI_2;
        self.pitch = 0.0;
    }

    fn basis(&self) -> glam::Mat3 {
        glam::Mat3::from_cols(self.right(), self.up(), self.forward())
    }

    /// Orbits by screen deltas around `pivot`, keeping the pivot at the same screen position.
    pub fn orbit_about(&mut self, pivot: Vec3, dx: f32, dy: f32) {
        let eye = self.eye();
        let old = self.basis();
        self.orbit(dx, dy);
        let rot = self.basis() * old.transpose();
        let new_eye = pivot + rot * (eye - pivot);
        self.target = new_eye + self.forward() * self.distance;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_pivot_on_screen() {
        for ortho in [false, true] {
            let mut c = Camera { ortho, ..Default::default() };
            let pivot = Vec3::new(120.0, 15.0, -300.0);
            let before = c.view_proj(1.6).project_point3(pivot);
            c.zoom_about(pivot, 0.7);
            let after = c.view_proj(1.6).project_point3(pivot);
            assert!((before.truncate() - after.truncate()).length() < 1e-4, "ortho={ortho}");
        }
    }

    #[test]
    fn orbit_about_keeps_pivot_fixed() {
        let mut c = Camera::default();
        let pivot = Vec3::new(300.0, 40.0, -120.0);
        let before = c.view_proj(1.5).project_point3(pivot);
        c.orbit_about(pivot, 37.0, -12.0);
        let after = c.view_proj(1.5).project_point3(pivot);
        assert!((before.truncate() - after.truncate()).length() < 1e-3, "{before} {after}");
    }

    #[test]
    fn reversed_depth_orders_near_over_far() {
        for ortho in [false, true] {
            let c = Camera { ortho, ..Default::default() };
            let vp = c.view_proj(1.0);
            let near = vp.project_point3(c.eye() + c.forward() * 10.0).z;
            let far = vp.project_point3(c.eye() + c.forward() * 5000.0).z;
            assert!(near > far, "ortho={ortho}: {near} {far}");
        }
    }

    #[test]
    fn top_view_orientation() {
        let mut c = Camera::default();
        c.top();
        let vp = c.view_proj(1.0);
        let px = vp.project_point3(c.target + Vec3::X * 10.0);
        let pz = vp.project_point3(c.target + Vec3::Z * 10.0);
        assert!(px.x > 0.0 && px.y.abs() < 1e-3, "+X is screen right");
        assert!(pz.y < 0.0 && pz.x.abs() < 1e-3, "+Z is screen down");
    }

    #[test]
    fn ray_through_centre_hits_target() {
        let c = Camera::default();
        let (o, d) = c.ray(0.0, 0.0, 1.5);
        let t = (c.target - o).dot(d);
        assert!((o + d * t - c.target).length() < 1e-2);
    }
}
