//! Native zero-webview 3D mesh loader (`.glb`, `.gltf`, `.obj`, `.stl`), offscreen `wgpu`
//! PBR/hemisphere renderer with pure-Rust software z-buffer fallback, and GPUI orbit viewer pane.
//!
//! Renders strictly on demand (load, drag-to-orbit/pan, scroll-to-zoom, mode/theme switch) so an
//! open 3D preview consumes 0 fps while idle.

use std::collections::HashSet;
use std::future::Future;
use std::io::{BufReader, Cursor};
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::task::{Context as TaskContext, Poll, Wake, Waker};
use std::thread::{self, Thread};

use anyhow::{Context as _, Result, bail, ensure};
use glam::{Mat3, Mat4, Vec2, Vec3, Vec4};
use gpui_kit::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    RenderImage, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, img, px,
};
use wgpu::util::DeviceExt as _;

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};

/// Fixed quiet Linear-dark header height for the 3D mesh viewer pane (`34px`).
pub const VIEWER_3D_TOOLBAR_HEIGHT_PX: f32 = 34.0;

/// Default offscreen framebuffer width in device pixels.
pub const DEFAULT_VIEWPORT_WIDTH: u32 = 640;

/// Default offscreen framebuffer height in device pixels.
pub const DEFAULT_VIEWPORT_HEIGHT: u32 = 520;

const DEFAULT_BASE_COLOR: Vec3 = Vec3::new(0.80, 0.82, 0.85);
const DEFAULT_FOV_Y_RADIANS: f32 = std::f32::consts::FRAC_PI_4;
const DEFAULT_YAW_RADIANS: f32 = 0.64;
const DEFAULT_PITCH_RADIANS: f32 = 0.42;
const MAX_PITCH_RADIANS: f32 = 1.50;

static NEXT_MESH_ID: AtomicU64 = AtomicU64::new(1);

const MESH_SHADER_WGSL: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    camera_pos_and_mode: vec4<f32>,
    key_light_dir: vec4<f32>,
    sky_color: vec4<f32>,
    ground_color: vec4<f32>,
    wire_color: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) base_color: vec3<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_pos = u.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.world_normal = in.normal;
    out.base_color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (u.camera_pos_and_mode.w > 0.5) {
        return vec4<f32>(u.wire_color.xyz, 1.0);
    }

    let view_vec = u.camera_pos_and_mode.xyz - in.world_pos;
    let view_len = max(length(view_vec), 1e-5);
    let v = view_vec / view_len;

    var n = normalize(in.world_normal);
    if (dot(n, v) < 0.0) {
        n = -n;
    }

    let l = normalize(u.key_light_dir.xyz);
    let ndotl = max(dot(n, l), 0.0);

    let fill_dir = normalize(vec3<f32>(-l.x, 0.25, -l.z));
    let fill = max(dot(n, fill_dir), 0.0) * 0.22;

    let h = normalize(l + v);
    let spec = pow(max(dot(n, h), 0.0), 48.0) * 0.28 * step(0.0001, ndotl);

    let hemi_t = clamp(0.5 * n.y + 0.5, 0.0, 1.0);
    let ambient = mix(u.ground_color.xyz, u.sky_color.xyz, hemi_t) * u.sky_color.w;

    let lit = in.base_color * (ambient + u.key_light_dir.w * ndotl + fill) + vec3<f32>(spec);
    return vec4<f32>(clamp(lit, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

/// Single 3D vertex with world/model position, unit surface normal, and linear base RGB color.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshVertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub color: Vec3,
}

/// Normalized triangle mesh with precomputed bounding box, center, auto-fit camera distance,
/// and deduplicated wireframe edge list.
#[derive(Debug, Clone)]
pub struct MeshData {
    id: u64,
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
    pub wireframe_indices: Vec<u32>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub center: Vec3,
    pub bounding_radius: f32,
    pub auto_fit_camera_radius: f32,
}

impl MeshData {
    /// Number of vertices in the mesh.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Number of triangles in the mesh.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Axis-aligned bounding box extents (`bounds_max - bounds_min`).
    pub fn extents(&self) -> Vec3 {
        self.bounds_max - self.bounds_min
    }
}

/// Shading mode for the 3D mesh viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderStyle {
    #[default]
    Shaded,
    Wireframe,
}

/// Active offscreen rasterization backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererBackend {
    Wgpu,
    Software,
}

/// Spherical orbit/pan/zoom camera centered on a 3D target point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub radius: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y_radians: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            radius: 3.0,
            yaw: DEFAULT_YAW_RADIANS,
            pitch: DEFAULT_PITCH_RADIANS,
            fov_y_radians: DEFAULT_FOV_Y_RADIANS,
        }
    }
}

impl OrbitCamera {
    /// Creates an auto-fitted orbit camera framing `mesh`.
    pub fn for_mesh(mesh: &MeshData) -> Self {
        Self {
            target: mesh.center,
            radius: mesh.auto_fit_camera_radius,
            yaw: DEFAULT_YAW_RADIANS,
            pitch: DEFAULT_PITCH_RADIANS,
            fov_y_radians: DEFAULT_FOV_Y_RADIANS,
        }
    }

    /// Resets target, distance, and orientation to frame `mesh`.
    pub fn reset_to_mesh(&mut self, mesh: &MeshData) {
        *self = Self::for_mesh(mesh);
    }

    /// Rotates azimuth (`delta_yaw`) and elevation (`delta_pitch`) in radians.
    pub fn orbit(&mut self, delta_yaw: f32, delta_pitch: f32) {
        self.yaw = (self.yaw + delta_yaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + delta_pitch).clamp(-MAX_PITCH_RADIANS, MAX_PITCH_RADIANS);
    }

    /// Translates `target` along the camera's local right and up axes.
    pub fn pan(&mut self, delta_right: f32, delta_up: f32) {
        let forward = (self.target - self.eye()).normalize_or_zero();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        self.target += right * delta_right + up * delta_up;
    }

    /// Multiplies camera distance by `factor`, clamped to `[min_radius, max_radius]`.
    pub fn zoom_by(&mut self, factor: f32, min_radius: f32, max_radius: f32) {
        if factor.is_finite() && factor > 0.0 {
            let lo = min_radius.max(1e-4);
            let hi = max_radius.max(lo);
            self.radius = (self.radius * factor).clamp(lo, hi);
        }
    }

    /// World-space eye position derived from `(target, radius, yaw, pitch)`.
    pub fn eye(&self) -> Vec3 {
        let (sin_p, cos_p) = self.pitch.sin_cos();
        let (sin_y, cos_y) = self.yaw.sin_cos();
        let offset = Vec3::new(cos_p * sin_y, sin_p, cos_p * cos_y) * self.radius;
        self.target + offset
    }

    /// Combined right-handed `[0, 1]` depth perspective projection and view matrix.
    pub fn view_proj(&self, aspect: f32, scene_radius: f32) -> Mat4 {
        let safe_aspect = if aspect.is_finite() && aspect > 1e-3 {
            aspect
        } else {
            1.0
        };
        let safe_scene = scene_radius.max(1e-3);
        let near = (self.radius - safe_scene * 2.5)
            .max(safe_scene * 0.01)
            .max(1e-4);
        let far = (self.radius + safe_scene * 4.5).max(near * 16.0);
        let proj = perspective_rh_z01(self.fov_y_radians, safe_aspect, near, far);
        let view = look_at_rh(self.eye(), self.target, Vec3::Y);
        proj * view
    }
}

fn perspective_rh_z01(fov_y_radians: f32, aspect_ratio: f32, z_near: f32, z_far: f32) -> Mat4 {
    let (sin_fov, cos_fov) = (0.5 * fov_y_radians).sin_cos();
    let h = cos_fov / sin_fov;
    let w = h / aspect_ratio;
    let r = z_far / (z_near - z_far);
    Mat4::from_cols(
        Vec4::new(w, 0.0, 0.0, 0.0),
        Vec4::new(0.0, h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, r, -1.0),
        Vec4::new(0.0, 0.0, r * z_near, 0.0),
    )
}

fn look_at_rh(eye: Vec3, center: Vec3, up: Vec3) -> Mat4 {
    let dir = (center - eye).normalize_or_zero();
    let s = dir.cross(up).normalize_or_zero();
    let u = s.cross(dir);
    Mat4::from_cols(
        Vec4::new(s.x, u.x, -dir.x, 0.0),
        Vec4::new(s.y, u.y, -dir.y, 0.0),
        Vec4::new(s.z, u.z, -dir.z, 0.0),
        Vec4::new(-s.dot(eye), -u.dot(eye), dir.dot(eye), 1.0),
    )
}

/// Loads a `.glb`, `.gltf`, `.obj`, or `.stl` mesh from `path`, computing missing vertex normals,
/// axis-aligned bounds, center, wireframe edges, and auto-fit camera radius.
pub fn load_mesh(path: &Path) -> Result<MeshData> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    match ext.as_str() {
        "glb" | "gltf" => load_gltf_file(path),
        "obj" => load_obj_file(path),
        "stl" => load_stl_file(path),
        other => bail!(
            "unsupported 3D mesh extension '.{other}' for {}",
            path.display()
        ),
    }
}

/// Loads an ASCII or binary `.stl` mesh from an in-memory byte slice.
pub fn load_stl_bytes(bytes: &[u8]) -> Result<MeshData> {
    ensure!(!bytes.is_empty(), "STL byte buffer is empty");
    let mut cursor = Cursor::new(bytes);
    let reader = stl_io::create_stl_reader(&mut cursor).context("failed to parse STL header")?;

    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    for tri_res in reader {
        let tri = tri_res.context("failed to read STL triangle")?;
        let p0 = Vec3::from_array(tri.vertices[0].0);
        let p1 = Vec3::from_array(tri.vertices[1].0);
        let p2 = Vec3::from_array(tri.vertices[2].0);

        let raw_n = Vec3::from_array(tri.normal.0);
        let normal = if raw_n.is_finite() && raw_n.length_squared() > 1e-6 {
            raw_n.normalize()
        } else {
            let cross = (p1 - p0).cross(p2 - p0);
            if cross.is_finite() && cross.length_squared() > 1e-12 {
                cross.normalize()
            } else {
                Vec3::Y
            }
        };

        let base = u32::try_from(vertices.len()).context("STL vertex count exceeds u32")?;
        vertices.push(MeshVertex {
            position: p0,
            normal,
            color: DEFAULT_BASE_COLOR,
        });
        vertices.push(MeshVertex {
            position: p1,
            normal,
            color: DEFAULT_BASE_COLOR,
        });
        vertices.push(MeshVertex {
            position: p2,
            normal,
            color: DEFAULT_BASE_COLOR,
        });
        indices.extend_from_slice(&[base, base + 1, base + 2]);
    }

    finalize_mesh(vertices, indices, false)
}

fn load_stl_file(path: &Path) -> Result<MeshData> {
    let bytes =
        std::fs::read(path).with_context(|| format!("failed to read STL {}", path.display()))?;
    load_stl_bytes(&bytes)
}

/// Loads a Wavefront `.obj` mesh from an in-memory byte slice, triangulating faces and computing
/// smooth area-weighted vertex normals when `vn` records are omitted.
pub fn load_obj_bytes(bytes: &[u8]) -> Result<MeshData> {
    ensure!(!bytes.is_empty(), "OBJ byte buffer is empty");
    let mut reader = BufReader::new(Cursor::new(bytes));
    let (models, materials_res) =
        tobj::load_obj_buf(&mut reader, &tobj::GPU_LOAD_OPTIONS, |_mtl_path| {
            Ok((Vec::new(), Default::default()))
        })
        .context("failed to parse OBJ geometry")?;
    let materials = materials_res.unwrap_or_default();
    build_obj_mesh(&models, &materials)
}

fn load_obj_file(path: &Path) -> Result<MeshData> {
    let (models, materials_res) = tobj::load_obj(path, &tobj::GPU_LOAD_OPTIONS)
        .with_context(|| format!("failed to parse OBJ {}", path.display()))?;
    let materials = materials_res.unwrap_or_default();
    build_obj_mesh(&models, &materials)
}

fn build_obj_mesh(models: &[tobj::Model], materials: &[tobj::Material]) -> Result<MeshData> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut needs_computed_normals = false;

    for model in models {
        let mesh = &model.mesh;
        if mesh.positions.len() < 9 || mesh.indices.len() < 3 {
            continue;
        }

        let vert_count = mesh.positions.len() / 3;
        let has_normals = mesh.normals.len() == mesh.positions.len();
        if !has_normals {
            needs_computed_normals = true;
        }

        let mat_color = mesh
            .material_id
            .and_then(|id| materials.get(id))
            .and_then(|m| m.diffuse)
            .map(|rgb| srgb_color_to_linear(Vec3::from_array(rgb)))
            .unwrap_or(DEFAULT_BASE_COLOR);

        let base_offset = u32::try_from(vertices.len()).context("OBJ vertex count exceeds u32")?;

        for i in 0..vert_count {
            let pos = Vec3::new(
                mesh.positions[i * 3],
                mesh.positions[i * 3 + 1],
                mesh.positions[i * 3 + 2],
            );
            let normal = if has_normals {
                Vec3::new(
                    mesh.normals[i * 3],
                    mesh.normals[i * 3 + 1],
                    mesh.normals[i * 3 + 2],
                )
            } else {
                Vec3::ZERO
            };
            vertices.push(MeshVertex {
                position: pos,
                normal,
                color: mat_color,
            });
        }

        for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
            indices.push(base_offset + a);
            indices.push(base_offset + b);
            indices.push(base_offset + c);
        }
    }

    finalize_mesh(vertices, indices, needs_computed_normals)
}

/// Loads a `.glb` or self-contained `.gltf` asset from an in-memory byte slice.
pub fn load_gltf_bytes(bytes: &[u8]) -> Result<MeshData> {
    ensure!(!bytes.is_empty(), "glTF byte buffer is empty");
    let (document, buffers, _images) =
        gltf::import_slice(bytes).context("failed to import glTF slice")?;
    build_gltf_mesh(&document, &buffers)
}

fn load_gltf_file(path: &Path) -> Result<MeshData> {
    let (document, buffers, _images) =
        gltf::import(path).with_context(|| format!("failed to import glTF {}", path.display()))?;
    build_gltf_mesh(&document, &buffers)
}

fn build_gltf_mesh(document: &gltf::Document, buffers: &[gltf::buffer::Data]) -> Result<MeshData> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut needs_normals = false;

    if document.scenes().len() > 0 {
        if let Some(default_scene) = document.default_scene() {
            for node in default_scene.nodes() {
                append_gltf_node(
                    &node,
                    Mat4::IDENTITY,
                    buffers,
                    &mut vertices,
                    &mut indices,
                    &mut needs_normals,
                )?;
            }
        } else {
            for scene in document.scenes() {
                for node in scene.nodes() {
                    append_gltf_node(
                        &node,
                        Mat4::IDENTITY,
                        buffers,
                        &mut vertices,
                        &mut indices,
                        &mut needs_normals,
                    )?;
                }
            }
        }
    }

    if vertices.is_empty() {
        for mesh in document.meshes() {
            append_gltf_primitives(
                &mesh,
                Mat4::IDENTITY,
                buffers,
                &mut vertices,
                &mut indices,
                &mut needs_normals,
            )?;
        }
    }

    finalize_mesh(vertices, indices, needs_normals)
}

fn append_gltf_node(
    node: &gltf::Node<'_>,
    parent_transform: Mat4,
    buffers: &[gltf::buffer::Data],
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
    needs_normals: &mut bool,
) -> Result<()> {
    let local = Mat4::from_cols_array_2d(&node.transform().matrix());
    let world = parent_transform * local;

    if let Some(mesh) = node.mesh() {
        append_gltf_primitives(&mesh, world, buffers, vertices, indices, needs_normals)?;
    }

    for child in node.children() {
        append_gltf_node(&child, world, buffers, vertices, indices, needs_normals)?;
    }

    Ok(())
}

fn append_gltf_primitives(
    mesh: &gltf::Mesh<'_>,
    world: Mat4,
    buffers: &[gltf::buffer::Data],
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
    needs_normals: &mut bool,
) -> Result<()> {
    let linear_mat3 = Mat3::from_mat4(world);
    let normal_matrix = linear_mat3
        .try_inverse()
        .map_or(linear_mat3, |inv| inv.transpose());

    for primitive in mesh.primitives() {
        let mode = primitive.mode();
        if !matches!(
            mode,
            gltf::mesh::Mode::Triangles
                | gltf::mesh::Mode::TriangleStrip
                | gltf::mesh::Mode::TriangleFan
        ) {
            continue;
        }

        let reader = primitive.reader(|buffer| buffers.get(buffer.index()).map(|d| d.0.as_slice()));
        let Some(pos_iter) = reader.read_positions() else {
            continue;
        };
        let raw_positions: Vec<[f32; 3]> = pos_iter.collect();
        if raw_positions.len() < 3 {
            continue;
        }

        let raw_normals: Option<Vec<[f32; 3]>> = reader.read_normals().map(Iterator::collect);
        let has_normals = raw_normals
            .as_ref()
            .is_some_and(|n| n.len() == raw_positions.len());
        if !has_normals {
            *needs_normals = true;
        }

        let factor = primitive
            .material()
            .pbr_metallic_roughness()
            .base_color_factor();
        let mat_color = Vec3::new(factor[0], factor[1], factor[2]);

        let raw_colors: Option<Vec<[f32; 4]>> =
            reader.read_colors(0).map(|c| c.into_rgba_f32().collect());

        let base_offset = u32::try_from(vertices.len()).context("glTF vertex count exceeds u32")?;

        for (idx, pos) in raw_positions.iter().enumerate() {
            let world_pos = world.transform_point3(Vec3::from_array(*pos));
            let world_normal = if let Some(norms) = &raw_normals
                && has_normals
            {
                (normal_matrix * Vec3::from_array(norms[idx])).normalize_or_zero()
            } else {
                Vec3::ZERO
            };
            let v_color = raw_colors
                .as_ref()
                .and_then(|cols| cols.get(idx))
                .map(|c| Vec3::new(c[0], c[1], c[2]) * mat_color)
                .unwrap_or(mat_color);

            vertices.push(MeshVertex {
                position: world_pos,
                normal: world_normal,
                color: v_color,
            });
        }

        let local_indices: Vec<u32> = match reader.read_indices() {
            Some(read_idx) => read_idx.into_u32().collect(),
            None => (0..raw_positions.len() as u32).collect(),
        };

        match mode {
            gltf::mesh::Mode::Triangles => {
                for &[a, b, c] in local_indices.as_chunks::<3>().0 {
                    indices.push(base_offset + a);
                    indices.push(base_offset + b);
                    indices.push(base_offset + c);
                }
            }
            gltf::mesh::Mode::TriangleStrip => {
                for i in 0..local_indices.len().saturating_sub(2) {
                    let (a, b, c) = if i % 2 == 0 {
                        (local_indices[i], local_indices[i + 1], local_indices[i + 2])
                    } else {
                        (local_indices[i + 1], local_indices[i], local_indices[i + 2])
                    };
                    indices.extend_from_slice(&[base_offset + a, base_offset + b, base_offset + c]);
                }
            }
            gltf::mesh::Mode::TriangleFan => {
                if let Some(&first) = local_indices.first() {
                    for i in 1..local_indices.len().saturating_sub(1) {
                        indices.extend_from_slice(&[
                            base_offset + first,
                            base_offset + local_indices[i],
                            base_offset + local_indices[i + 1],
                        ]);
                    }
                }
            }
            _ => {}
        }
    }

    Ok(())
}

fn finalize_mesh(
    mut vertices: Vec<MeshVertex>,
    indices: Vec<u32>,
    force_recompute_missing_normals: bool,
) -> Result<MeshData> {
    ensure!(!vertices.is_empty(), "mesh contains zero vertices");
    ensure!(
        indices.len() >= 3 && indices.len().is_multiple_of(3),
        "mesh contains no valid triangles"
    );

    let vert_len = vertices.len();
    for &idx in &indices {
        ensure!(
            (idx as usize) < vert_len,
            "mesh triangle index {idx} out of bounds ({vert_len} vertices)"
        );
    }

    let any_missing_normal = force_recompute_missing_normals
        || vertices
            .iter()
            .any(|v| !v.normal.is_finite() || v.normal.length_squared() < 1e-6);

    if any_missing_normal {
        let mut accumulated = vec![Vec3::ZERO; vert_len];
        for &[t0, t1, t2] in indices.as_chunks::<3>().0 {
            let i0 = t0 as usize;
            let i1 = t1 as usize;
            let i2 = t2 as usize;
            let face_n = (vertices[i1].position - vertices[i0].position)
                .cross(vertices[i2].position - vertices[i0].position);
            if face_n.is_finite() {
                accumulated[i0] += face_n;
                accumulated[i1] += face_n;
                accumulated[i2] += face_n;
            }
        }

        for (idx, v) in vertices.iter_mut().enumerate() {
            if !v.normal.is_finite() || v.normal.length_squared() < 1e-6 {
                let acc = accumulated[idx];
                v.normal = if acc.length_squared() > 1e-12 {
                    acc.normalize()
                } else {
                    Vec3::Y
                };
            } else {
                v.normal = v.normal.normalize();
            }
        }
    } else {
        for v in &mut vertices {
            v.normal = v.normal.normalize();
        }
    }

    let mut bounds_min = Vec3::splat(f32::INFINITY);
    let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
    for v in &vertices {
        ensure!(
            v.position.is_finite(),
            "mesh contains non-finite vertex position"
        );
        bounds_min = bounds_min.min(v.position);
        bounds_max = bounds_max.max(v.position);
    }

    let center = 0.5 * (bounds_min + bounds_max);
    let mut max_dist_sq = 0.0_f32;
    for v in &vertices {
        max_dist_sq = max_dist_sq.max((v.position - center).length_squared());
    }
    let bounding_radius = max_dist_sq.sqrt().max(1e-3);
    let half_fov_sin = (0.5 * DEFAULT_FOV_Y_RADIANS).sin();
    let auto_fit_camera_radius = (bounding_radius / half_fov_sin) * 1.18;

    let mut edge_set = HashSet::with_capacity(indices.len());
    let mut wireframe_indices = Vec::with_capacity(indices.len() * 2);
    for &[t0, t1, t2] in indices.as_chunks::<3>().0 {
        for (a, b) in [(t0, t1), (t1, t2), (t2, t0)] {
            if a == b {
                continue;
            }
            let key = (a.min(b), a.max(b));
            if edge_set.insert(key) {
                wireframe_indices.push(key.0);
                wireframe_indices.push(key.1);
            }
        }
    }

    Ok(MeshData {
        id: NEXT_MESH_ID.fetch_add(1, Ordering::Relaxed),
        vertices,
        indices,
        wireframe_indices,
        bounds_min,
        bounds_max,
        center,
        bounding_radius,
        auto_fit_camera_radius,
    })
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_color_to_linear(srgb: Vec3) -> Vec3 {
    Vec3::new(
        srgb_channel_to_linear(srgb.x),
        srgb_channel_to_linear(srgb.y),
        srgb_channel_to_linear(srgb.z),
    )
}

fn linear_to_srgb_u8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let srgb = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round() as u8
}

struct ThreadParkWaker(Thread);

impl Wake for ThreadParkWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on_future<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadParkWaker(thread::current())));
    let mut cx = TaskContext::from_waker(&waker);
    let mut pinned = pin!(future);
    loop {
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(val) => return val,
            Poll::Pending => thread::park(),
        }
    }
}

struct CachedGpuMesh {
    mesh_id: u64,
    vertex_buffer: wgpu::Buffer,
    triangle_index_buffer: wgpu::Buffer,
    triangle_index_count: u32,
    wire_index_buffer: Option<wgpu::Buffer>,
    wire_index_count: u32,
}

struct CachedOffscreenTarget {
    width: u32,
    height: u32,
    padded_bytes_per_row: u32,
    color_texture: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    staging_buffer: wgpu::Buffer,
}

struct WgpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    shaded_pipeline: wgpu::RenderPipeline,
    wire_pipeline: wgpu::RenderPipeline,
    cached_mesh: Option<CachedGpuMesh>,
    cached_target: Option<CachedOffscreenTarget>,
}

const VERTEX_BYTE_STRIDE: u64 = 36;
const UNIFORM_BYTE_SIZE: u64 = 144;

impl WgpuContext {
    fn try_new() -> Option<Self> {
        if wgpu::Instance::enabled_backend_features().is_empty() {
            return None;
        }

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on_future(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            ..Default::default()
        }))
        .or_else(|_| {
            block_on_future(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: true,
                compatible_surface: None,
                ..Default::default()
            }))
        })
        .ok()?;

        let (device, queue) =
            block_on_future(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("beep-viewer-3d-shader"),
            source: wgpu::ShaderSource::Wgsl(MESH_SHADER_WGSL.into()),
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("beep-viewer-3d-uniforms"),
            size: UNIFORM_BYTE_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("beep-viewer-3d-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(UNIFORM_BYTE_SIZE),
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("beep-viewer-3d-bg"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("beep-viewer-3d-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let attributes = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 24,
                shader_location: 2,
            },
        ];

        let shaded_pipeline =
            create_mesh_pipeline(&device, &pipeline_layout, &shader, &attributes, false);
        let wire_pipeline =
            create_mesh_pipeline(&device, &pipeline_layout, &shader, &attributes, true);

        Some(Self {
            device,
            queue,
            uniform_buffer,
            bind_group,
            shaded_pipeline,
            wire_pipeline,
            cached_mesh: None,
            cached_target: None,
        })
    }

    fn ensure_mesh_uploaded(&mut self, mesh: &MeshData) -> Result<()> {
        if self
            .cached_mesh
            .as_ref()
            .is_some_and(|m| m.mesh_id == mesh.id)
        {
            return Ok(());
        }

        let mut v_bytes = Vec::with_capacity(mesh.vertices.len() * VERTEX_BYTE_STRIDE as usize);
        for v in &mesh.vertices {
            for f in [
                v.position.x,
                v.position.y,
                v.position.z,
                v.normal.x,
                v.normal.y,
                v.normal.z,
                v.color.x,
                v.color.y,
                v.color.z,
            ] {
                v_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }

        let mut tri_bytes = Vec::with_capacity(mesh.indices.len() * 4);
        for &idx in &mesh.indices {
            tri_bytes.extend_from_slice(&idx.to_le_bytes());
        }

        let vertex_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("beep-viewer-3d-vbo"),
                contents: &v_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });
        let triangle_index_buffer =
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("beep-viewer-3d-ibo"),
                    contents: &tri_bytes,
                    usage: wgpu::BufferUsages::INDEX,
                });

        let (wire_index_buffer, wire_index_count) = if mesh.wireframe_indices.is_empty() {
            (None, 0)
        } else {
            let mut w_bytes = Vec::with_capacity(mesh.wireframe_indices.len() * 4);
            for &idx in &mesh.wireframe_indices {
                w_bytes.extend_from_slice(&idx.to_le_bytes());
            }
            let buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("beep-viewer-3d-wire-ibo"),
                    contents: &w_bytes,
                    usage: wgpu::BufferUsages::INDEX,
                });
            let count = u32::try_from(mesh.wireframe_indices.len())
                .context("wireframe index count exceeds u32")?;
            (Some(buf), count)
        };

        let triangle_index_count =
            u32::try_from(mesh.indices.len()).context("triangle index count exceeds u32")?;

        self.cached_mesh = Some(CachedGpuMesh {
            mesh_id: mesh.id,
            vertex_buffer,
            triangle_index_buffer,
            triangle_index_count,
            wire_index_buffer,
            wire_index_count,
        });

        Ok(())
    }

    fn ensure_target(&mut self, width: u32, height: u32) {
        if self
            .cached_target
            .as_ref()
            .is_some_and(|t| t.width == width && t.height == height)
        {
            return;
        }

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = width * 4;
        let padded_bytes_per_row = unpadded.div_ceil(align) * align;

        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };

        let color_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("beep-viewer-3d-color"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let color_view = color_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("beep-viewer-3d-depth"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let staging_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("beep-viewer-3d-staging"),
            size: u64::from(padded_bytes_per_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        self.cached_target = Some(CachedOffscreenTarget {
            width,
            height,
            padded_bytes_per_row,
            color_texture,
            color_view,
            depth_view,
            staging_buffer,
        });
    }

    fn render_frame(
        &mut self,
        mesh: &MeshData,
        camera: &OrbitCamera,
        style: RenderStyle,
        width: u32,
        height: u32,
        dark: bool,
    ) -> Result<Arc<RenderImage>> {
        self.ensure_mesh_uploaded(mesh)?;
        self.ensure_target(width, height);

        let lighting = SceneLighting::for_mode(dark);
        let view_proj = camera.view_proj(width as f32 / height as f32, mesh.bounding_radius);
        let eye = camera.eye();
        let uniform_bytes =
            encode_uniforms(view_proj, eye, style == RenderStyle::Wireframe, &lighting);
        self.queue
            .write_buffer(&self.uniform_buffer, 0, &uniform_bytes);

        let Some(gpu_mesh) = &self.cached_mesh else {
            bail!("GPU mesh buffer missing after upload");
        };
        let Some(target) = &self.cached_target else {
            bail!("GPU render target missing after allocation");
        };

        // Clear alpha to 0.0 while keeping IEC-linear `#0f1011` / `#fafafa` RGB so untouched
        // background texels can be stamped to exact `clear_srgb_bgra` without 1-ULP GPU LUT drift.
        let clear = wgpu::Color {
            r: f64::from(lighting.clear_linear.x),
            g: f64::from(lighting.clear_linear.y),
            b: f64::from(lighting.clear_linear.z),
            a: 0.0,
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("beep-viewer-3d-encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("beep-viewer-3d-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, gpu_mesh.vertex_buffer.slice(..));

            match style {
                RenderStyle::Shaded => {
                    pass.set_pipeline(&self.shaded_pipeline);
                    pass.set_index_buffer(
                        gpu_mesh.triangle_index_buffer.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    pass.draw_indexed(0..gpu_mesh.triangle_index_count, 0, 0..1);
                }
                RenderStyle::Wireframe => {
                    if let Some(wire_ibo) = &gpu_mesh.wire_index_buffer
                        && gpu_mesh.wire_index_count > 0
                    {
                        pass.set_pipeline(&self.wire_pipeline);
                        pass.set_index_buffer(wire_ibo.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..gpu_mesh.wire_index_count, 0, 0..1);
                    }
                }
            }
        }

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.color_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &target.staging_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(target.padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        self.queue.submit(Some(encoder.finish()));

        let slice = target.staging_buffer.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|err| anyhow::anyhow!("wgpu device poll failed: {err:?}"))?;
        rx.recv()
            .context("wgpu readback channel closed")?
            .context("wgpu staging buffer map failed")?;

        let unpadded_row = (width * 4) as usize;
        let padded_row = target.padded_bytes_per_row as usize;
        let mut bgra = Vec::with_capacity(unpadded_row * height as usize);
        {
            let mapped = slice
                .get_mapped_range()
                .context("failed to read mapped staging buffer")?;
            for row in 0..height as usize {
                let start = row * padded_row;
                bgra.extend_from_slice(&mapped[start..start + unpadded_row]);
            }
        }
        target.staging_buffer.unmap();

        // Swap straight RGBA8 -> straight BGRA8 expected by `gpui_kit::RenderImage`, stamping
        // untouched background pixels (`alpha == 0`) to exact `clear_srgb_bgra` (`#0f1011` / `#fafafa`).
        for pixel in bgra.as_chunks_mut::<4>().0 {
            if pixel[3] == 0 {
                *pixel = lighting.clear_srgb_bgra;
            } else {
                pixel.swap(0, 2);
            }
        }

        let buffer = image::RgbaImage::from_raw(width, height, bgra)
            .context("wgpu readback dimensions mismatch")?;
        Ok(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
    }
}

fn create_mesh_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    attributes: &[wgpu::VertexAttribute],
    wireframe_lines: bool,
) -> wgpu::RenderPipeline {
    let topology = if wireframe_lines {
        wgpu::PrimitiveTopology::LineList
    } else {
        wgpu::PrimitiveTopology::TriangleList
    };

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if wireframe_lines {
            "beep-viewer-3d-wire-pipeline"
        } else {
            "beep-viewer-3d-shaded-pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: VERTEX_BYTE_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

struct SceneLighting {
    clear_srgb_bgra: [u8; 4],
    clear_linear: Vec3,
    key_dir: Vec3,
    key_intensity: f32,
    sky_color: Vec3,
    ground_color: Vec3,
    ambient_intensity: f32,
    wire_linear: Vec3,
    wire_srgb_bgra: [u8; 4],
}

impl SceneLighting {
    fn for_mode(dark: bool) -> Self {
        let (clear_rgb_u8, wire_rgb_u8) = if dark {
            ([0x0F, 0x10, 0x11], [0xE3, 0xE4, 0xE6])
        } else {
            ([0xFA, 0xFA, 0xFA], [0x18, 0x19, 0x1C])
        };

        let clear_srgb = Vec3::new(
            f32::from(clear_rgb_u8[0]) / 255.0,
            f32::from(clear_rgb_u8[1]) / 255.0,
            f32::from(clear_rgb_u8[2]) / 255.0,
        );
        let wire_srgb = Vec3::new(
            f32::from(wire_rgb_u8[0]) / 255.0,
            f32::from(wire_rgb_u8[1]) / 255.0,
            f32::from(wire_rgb_u8[2]) / 255.0,
        );

        Self {
            clear_srgb_bgra: [clear_rgb_u8[2], clear_rgb_u8[1], clear_rgb_u8[0], 0xFF],
            clear_linear: srgb_color_to_linear(clear_srgb),
            key_dir: Vec3::new(0.55, 0.78, 0.45).normalize(),
            key_intensity: 0.78,
            sky_color: Vec3::new(0.92, 0.95, 1.0),
            ground_color: Vec3::new(0.28, 0.27, 0.26),
            ambient_intensity: 0.34,
            wire_linear: srgb_color_to_linear(wire_srgb),
            wire_srgb_bgra: [wire_rgb_u8[2], wire_rgb_u8[1], wire_rgb_u8[0], 0xFF],
        }
    }
}

fn encode_uniforms(
    view_proj: Mat4,
    eye: Vec3,
    wireframe: bool,
    lighting: &SceneLighting,
) -> [u8; UNIFORM_BYTE_SIZE as usize] {
    let mut floats = [0.0_f32; 36];
    floats[0..16].copy_from_slice(&view_proj.to_cols_array());
    floats[16..20].copy_from_slice(&[eye.x, eye.y, eye.z, if wireframe { 1.0 } else { 0.0 }]);
    floats[20..24].copy_from_slice(&[
        lighting.key_dir.x,
        lighting.key_dir.y,
        lighting.key_dir.z,
        lighting.key_intensity,
    ]);
    floats[24..28].copy_from_slice(&[
        lighting.sky_color.x,
        lighting.sky_color.y,
        lighting.sky_color.z,
        lighting.ambient_intensity,
    ]);
    floats[28..32].copy_from_slice(&[
        lighting.ground_color.x,
        lighting.ground_color.y,
        lighting.ground_color.z,
        0.45,
    ]);
    floats[32..36].copy_from_slice(&[
        lighting.wire_linear.x,
        lighting.wire_linear.y,
        lighting.wire_linear.z,
        0.05,
    ]);

    let mut bytes = [0_u8; UNIFORM_BYTE_SIZE as usize];
    for (idx, f) in floats.iter().enumerate() {
        bytes[idx * 4..(idx + 1) * 4].copy_from_slice(&f.to_le_bytes());
    }
    bytes
}

/// Offscreen 3D mesh renderer backed by native `wgpu` (`31.0.1`) with automatic fallback to a
/// pure-Rust software z-buffer rasterizer on headless CI or adapter-less systems.
pub struct OffscreenRenderer {
    wgpu: Option<WgpuContext>,
}

impl Default for OffscreenRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl OffscreenRenderer {
    /// Initializes a hardware/fallback `wgpu` offscreen renderer if an adapter is available,
    /// otherwise falls back cleanly to the pure-Rust software z-buffer rasterizer.
    pub fn new() -> Self {
        Self {
            wgpu: WgpuContext::try_new(),
        }
    }

    /// Creates an offscreen renderer pinned to the deterministic pure-Rust software rasterizer.
    pub fn new_software() -> Self {
        Self { wgpu: None }
    }

    /// Reports whether frames are currently rasterized via `wgpu` or the software z-buffer.
    pub fn backend(&self) -> RendererBackend {
        if self.wgpu.is_some() {
            RendererBackend::Wgpu
        } else {
            RendererBackend::Software
        }
    }

    /// Releases cached GPU vertex buffers and render targets.
    pub fn clear_cached_buffers(&mut self) {
        if let Some(ctx) = &mut self.wgpu {
            ctx.cached_mesh = None;
            ctx.cached_target = None;
        }
    }

    /// Renders `mesh` from `camera` into an offscreen `width x height` straight-BGRA8 `RenderImage`.
    pub fn render(
        &mut self,
        mesh: &MeshData,
        camera: &OrbitCamera,
        style: RenderStyle,
        width: u32,
        height: u32,
        dark: bool,
    ) -> Result<Arc<RenderImage>> {
        ensure!(
            width > 0 && height > 0,
            "3D render target dimensions must be positive"
        );

        if let Some(ctx) = &mut self.wgpu {
            match ctx.render_frame(mesh, camera, style, width, height, dark) {
                Ok(img) => return Ok(img),
                Err(err) => {
                    tracing::warn!("wgpu offscreen render failed, using software fallback: {err}");
                    self.wgpu = None;
                }
            }
        }

        render_mesh_software(mesh, camera, style, width, height, dark)
    }
}

/// Pure-Rust perspective-correct z-buffer software rasterizer matching the WGSL lighting model.
pub fn render_mesh_software(
    mesh: &MeshData,
    camera: &OrbitCamera,
    style: RenderStyle,
    width: u32,
    height: u32,
    dark: bool,
) -> Result<Arc<RenderImage>> {
    ensure!(
        width > 0 && height > 0,
        "software 3D rasterizer dimensions must be positive"
    );

    let w_usize = width as usize;
    let h_usize = height as usize;
    let pixel_count = w_usize
        .checked_mul(h_usize)
        .context("viewport dimensions overflow")?;

    let lighting = SceneLighting::for_mode(dark);
    let mut bgra = vec![0_u8; pixel_count * 4];
    for px_slice in bgra.as_chunks_mut::<4>().0 {
        *px_slice = lighting.clear_srgb_bgra;
    }
    let mut depth = vec![1.0_f32; pixel_count];

    let view_proj = camera.view_proj(width as f32 / height as f32, mesh.bounding_radius);
    let eye = camera.eye();
    let w_f = width as f32;
    let h_f = height as f32;

    let clip_coords: Vec<Vec4> = mesh
        .vertices
        .iter()
        .map(|v| view_proj * Vec4::new(v.position.x, v.position.y, v.position.z, 1.0))
        .collect();

    match style {
        RenderStyle::Shaded => {
            let fill_dir = Vec3::new(-lighting.key_dir.x, 0.25, -lighting.key_dir.z).normalize();

            for &[t0, t1, t2] in mesh.indices.as_chunks::<3>().0 {
                let (i0, i1, i2) = (t0 as usize, t1 as usize, t2 as usize);
                let (c0, c1, c2) = (clip_coords[i0], clip_coords[i1], clip_coords[i2]);

                if c0.w <= 1e-4 || c1.w <= 1e-4 || c2.w <= 1e-4 {
                    continue;
                }

                let inv_w0 = 1.0 / c0.w;
                let inv_w1 = 1.0 / c1.w;
                let inv_w2 = 1.0 / c2.w;

                let ndc0 = c0.truncate() * inv_w0;
                let ndc1 = c1.truncate() * inv_w1;
                let ndc2 = c2.truncate() * inv_w2;

                if (ndc0.z < 0.0 && ndc1.z < 0.0 && ndc2.z < 0.0)
                    || (ndc0.z > 1.0 && ndc1.z > 1.0 && ndc2.z > 1.0)
                {
                    continue;
                }

                let s0 = Vec2::new((ndc0.x * 0.5 + 0.5) * w_f, (0.5 - ndc0.y * 0.5) * h_f);
                let s1 = Vec2::new((ndc1.x * 0.5 + 0.5) * w_f, (0.5 - ndc1.y * 0.5) * h_f);
                let s2 = Vec2::new((ndc2.x * 0.5 + 0.5) * w_f, (0.5 - ndc2.y * 0.5) * h_f);

                let area = edge_fn(s0, s1, s2);
                if area.abs() < 1e-5 {
                    continue;
                }
                let inv_area = 1.0 / area;

                let min_x = s0.x.min(s1.x).min(s2.x).floor().max(0.0) as u32;
                let max_x = s0.x.max(s1.x).max(s2.x).ceil().min(w_f - 1.0) as u32;
                let min_y = s0.y.min(s1.y).min(s2.y).floor().max(0.0) as u32;
                let max_y = s0.y.max(s1.y).max(s2.y).ceil().min(h_f - 1.0) as u32;

                if min_x > max_x || min_y > max_y {
                    continue;
                }

                let (v0, v1, v2) = (mesh.vertices[i0], mesh.vertices[i1], mesh.vertices[i2]);

                for py in min_y..=max_y {
                    for px_x in min_x..=max_x {
                        let p = Vec2::new(px_x as f32 + 0.5, py as f32 + 0.5);
                        let b0 = edge_fn(s1, s2, p) * inv_area;
                        let b1 = edge_fn(s2, s0, p) * inv_area;
                        let b2 = 1.0 - b0 - b1;

                        if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                            continue;
                        }

                        let z = b0 * ndc0.z + b1 * ndc1.z + b2 * ndc2.z;
                        if !(0.0..=1.0).contains(&z) {
                            continue;
                        }

                        let idx = py as usize * w_usize + px_x as usize;
                        if z >= depth[idx] {
                            continue;
                        }
                        depth[idx] = z;

                        let pw0 = b0 * inv_w0;
                        let pw1 = b1 * inv_w1;
                        let pw2 = b2 * inv_w2;
                        let pw_sum = (pw0 + pw1 + pw2).max(1e-8);
                        let (k0, k1, k2) = (pw0 / pw_sum, pw1 / pw_sum, pw2 / pw_sum);

                        let world_pos = v0.position * k0 + v1.position * k1 + v2.position * k2;
                        let mut n =
                            (v0.normal * k0 + v1.normal * k1 + v2.normal * k2).normalize_or_zero();
                        let base_color = v0.color * k0 + v1.color * k1 + v2.color * k2;

                        let v_dir = (eye - world_pos).normalize_or_zero();
                        if n.dot(v_dir) < 0.0 {
                            n = -n;
                        }

                        let ndotl = n.dot(lighting.key_dir).max(0.0);
                        let fill = n.dot(fill_dir).max(0.0) * 0.22;
                        let spec = if ndotl > 0.0001 {
                            let h_vec = (lighting.key_dir + v_dir).normalize_or_zero();
                            n.dot(h_vec).max(0.0).powf(48.0) * 0.28
                        } else {
                            0.0
                        };

                        let hemi_t = (0.5 * n.y + 0.5).clamp(0.0, 1.0);
                        let ambient = lighting.ground_color.lerp(lighting.sky_color, hemi_t)
                            * lighting.ambient_intensity;

                        let lit = base_color * (ambient + lighting.key_intensity * ndotl + fill)
                            + Vec3::splat(spec);

                        let out = &mut bgra[idx * 4..idx * 4 + 4];
                        out[0] = linear_to_srgb_u8(lit.z);
                        out[1] = linear_to_srgb_u8(lit.y);
                        out[2] = linear_to_srgb_u8(lit.x);
                        out[3] = 0xFF;
                    }
                }
            }
        }
        RenderStyle::Wireframe => {
            for &[e0, e1] in mesh.wireframe_indices.as_chunks::<2>().0 {
                let c0 = clip_coords[e0 as usize];
                let c1 = clip_coords[e1 as usize];
                if c0.w <= 1e-4 || c1.w <= 1e-4 {
                    continue;
                }
                let ndc0 = c0.truncate() / c0.w;
                let ndc1 = c1.truncate() / c1.w;

                let p0 = Vec3::new(
                    (ndc0.x * 0.5 + 0.5) * w_f,
                    (0.5 - ndc0.y * 0.5) * h_f,
                    ndc0.z,
                );
                let p1 = Vec3::new(
                    (ndc1.x * 0.5 + 0.5) * w_f,
                    (0.5 - ndc1.y * 0.5) * h_f,
                    ndc1.z,
                );
                draw_wire_segment(
                    p0,
                    p1,
                    width as i32,
                    height as i32,
                    &lighting.wire_srgb_bgra,
                    &mut depth,
                    &mut bgra,
                );
            }
        }
    }

    let buffer = image::RgbaImage::from_raw(width, height, bgra)
        .context("software rasterizer buffer size mismatch")?;
    Ok(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

#[inline]
fn edge_fn(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x)
}

fn draw_wire_segment(
    p0: Vec3,
    p1: Vec3,
    width: i32,
    height: i32,
    color_bgra: &[u8; 4],
    depth: &mut [f32],
    bgra: &mut [u8],
) {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let steps = dx.abs().max(dy.abs()).ceil() as i32;
    if steps <= 0 || steps > (width + height) * 4 {
        return;
    }

    let inv = 1.0 / steps as f32;
    for step in 0..=steps {
        let t = step as f32 * inv;
        let x = (p0.x + dx * t).round() as i32;
        let y = (p0.y + dy * t).round() as i32;
        let z = p0.z + (p1.z - p0.z) * t;

        if x < 0 || x >= width || y < 0 || y >= height || !(0.0..=1.0).contains(&z) {
            continue;
        }
        let idx = y as usize * width as usize + x as usize;
        if z <= depth[idx] {
            depth[idx] = z;
            bgra[idx * 4..idx * 4 + 4].copy_from_slice(color_bgra);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Orbit,
    Pan,
}

#[derive(Debug, Clone, Copy)]
struct ActiveDrag {
    mode: DragMode,
    last_pos: Point<Pixels>,
}

/// Interactive GPUI 3D mesh preview pane with 34px quiet header, orbit/pan/zoom camera,
/// wireframe/shaded toggle, and 0-fps idle rendering.
pub struct Viewer3dPane {
    open: bool,
    title: SharedString,
    mesh: Option<MeshData>,
    camera: OrbitCamera,
    style: RenderStyle,
    renderer: OffscreenRenderer,
    rendered: Option<Arc<RenderImage>>,
    rendered_dark: Option<bool>,
    viewport_size: (u32, u32),
    drag: Option<ActiveDrag>,
    error: Option<String>,
}

impl Default for Viewer3dPane {
    fn default() -> Self {
        Self::new()
    }
}

impl Viewer3dPane {
    /// Creates a closed 3D viewer pane.
    pub fn new() -> Self {
        Self {
            open: false,
            title: SharedString::default(),
            mesh: None,
            camera: OrbitCamera::default(),
            style: RenderStyle::Shaded,
            renderer: OffscreenRenderer::new(),
            rendered: None,
            rendered_dark: None,
            viewport_size: (DEFAULT_VIEWPORT_WIDTH, DEFAULT_VIEWPORT_HEIGHT),
            drag: None,
            error: None,
        }
    }

    /// Creates an open 3D viewer pane loaded from a `.glb`, `.gltf`, `.obj`, or `.stl` file.
    pub fn from_file(path: impl AsRef<Path>) -> Self {
        let mut pane = Self::new();
        pane.load_file_inner(path.as_ref(), true);
        pane
    }

    /// Creates an open 3D viewer pane initialized with an already-loaded `MeshData`.
    pub fn from_mesh(title: impl Into<SharedString>, mesh: MeshData) -> Self {
        let mut pane = Self::new();
        pane.load_mesh_inner(title.into(), mesh, true);
        pane
    }

    /// True while the 3D viewer pane is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Current filename or title in the toolbar.
    pub fn title(&self) -> &str {
        self.title.as_ref()
    }

    /// Loaded mesh metadata and geometry, if valid.
    pub fn mesh(&self) -> Option<&MeshData> {
        self.mesh.as_ref()
    }

    /// Current orbit camera state.
    pub fn camera(&self) -> &OrbitCamera {
        &self.camera
    }

    /// Current shading mode (`Shaded` or `Wireframe`).
    pub fn render_style(&self) -> RenderStyle {
        self.style
    }

    /// Active rasterization backend (`Wgpu` or `Software`).
    pub fn backend(&self) -> RendererBackend {
        self.renderer.backend()
    }

    /// Latest rendered offscreen frame, if available.
    pub fn rendered_image(&self) -> Option<&Arc<RenderImage>> {
        self.rendered.as_ref()
    }

    /// Latest load or render error message, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Loads a `.glb`, `.gltf`, `.obj`, or `.stl` file from disk, fits the camera, and renders 1 frame.
    pub fn open_file(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let dark = BeepPalette::current(cx).dark;
        self.load_file_inner(path.as_ref(), dark);
        cx.notify();
    }

    /// Displays an in-memory `MeshData`, fits the camera, and renders 1 frame.
    pub fn open_mesh(
        &mut self,
        title: impl Into<SharedString>,
        mesh: MeshData,
        cx: &mut Context<Self>,
    ) {
        let dark = BeepPalette::current(cx).dark;
        self.load_mesh_inner(title.into(), mesh, dark);
        cx.notify();
    }

    /// Resets orbit camera position and zoom to auto-fit the active mesh.
    pub fn reset_camera(&mut self, cx: &mut Context<Self>) {
        let Some(mesh) = &self.mesh else {
            return;
        };
        self.camera.reset_to_mesh(mesh);
        let dark = BeepPalette::current(cx).dark;
        self.rerender_frame(dark);
        cx.notify();
    }

    /// Toggles between `RenderStyle::Shaded` and `RenderStyle::Wireframe`.
    pub fn toggle_wireframe(&mut self, cx: &mut Context<Self>) {
        let next = match self.style {
            RenderStyle::Shaded => RenderStyle::Wireframe,
            RenderStyle::Wireframe => RenderStyle::Shaded,
        };
        self.set_render_style(next, cx);
    }

    /// Sets the active `RenderStyle` and re-renders a single frame.
    pub fn set_render_style(&mut self, style: RenderStyle, cx: &mut Context<Self>) {
        if self.style == style {
            return;
        }
        self.style = style;
        let dark = BeepPalette::current(cx).dark;
        self.rerender_frame(dark);
        cx.notify();
    }

    /// Closes the 3D viewer pane and drops cached mesh, GPU buffers, and frame images.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.title = SharedString::default();
        self.mesh = None;
        self.rendered = None;
        self.rendered_dark = None;
        self.drag = None;
        self.error = None;
        self.renderer.clear_cached_buffers();
        cx.notify();
    }

    fn load_file_inner(&mut self, path: &Path, dark: bool) {
        let label = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("Model")
            .to_owned();

        match load_mesh(path) {
            Ok(mesh) => self.load_mesh_inner(SharedString::from(label), mesh, dark),
            Err(err) => {
                self.open = true;
                self.title = SharedString::from(label);
                self.mesh = None;
                self.rendered = None;
                self.rendered_dark = None;
                self.drag = None;
                self.error = Some(format!("{err:#}"));
            }
        }
    }

    fn load_mesh_inner(&mut self, title: SharedString, mesh: MeshData, dark: bool) {
        self.open = true;
        self.title = title;
        self.camera = OrbitCamera::for_mesh(&mesh);
        self.style = RenderStyle::Shaded;
        self.drag = None;
        self.error = None;
        self.mesh = Some(mesh);
        self.rerender_frame(dark);
    }

    fn rerender_frame(&mut self, dark: bool) {
        let Some(mesh) = &self.mesh else {
            return;
        };
        let (w, h) = self.viewport_size;
        match self
            .renderer
            .render(mesh, &self.camera, self.style, w, h, dark)
        {
            Ok(image) => {
                self.rendered = Some(image);
                self.rendered_dark = Some(dark);
                self.error = None;
            }
            Err(err) => {
                self.rendered = None;
                self.error = Some(format!("{err:#}"));
            }
        }
    }
}

impl Render for Viewer3dPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let palette = BeepPalette::current(cx);
        if self.mesh.is_some() && self.rendered_dark != Some(palette.dark) {
            self.rerender_frame(palette.dark);
        }

        let has_mesh = self.mesh.is_some();
        let mut left = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(icons::render_glyph(UiGlyph::Artifacts, 12.5, palette.dim))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .text_color(palette.fg)
                    .child(self.title.clone()),
            );

        if let Some(mesh) = &self.mesh {
            let stats = format!(
                "{} verts · {} tris",
                mesh.vertex_count(),
                mesh.triangle_count()
            );
            left = left.child(
                div()
                    .flex_shrink_0()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.0))
                    .text_color(palette.dim)
                    .child(SharedString::from(stats)),
            );
        }

        let wireframe_active = self.style == RenderStyle::Wireframe;
        let mode_label = match self.style {
            RenderStyle::Shaded => "Wireframe",
            RenderStyle::Wireframe => "Shaded",
        };
        let reset_icon_color = if has_mesh {
            palette.muted
        } else {
            palette.dim.opacity(0.45)
        };

        let controls = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(render_3d_action_button(
                "viewer-3d-toggle-mode",
                None,
                mode_label,
                has_mesh,
                wireframe_active,
                &palette,
                cx.listener(|this, _, _, cx| this.toggle_wireframe(cx)),
            ))
            .child(render_3d_action_button(
                "viewer-3d-reset-camera",
                Some(icons::render_glyph(
                    UiGlyph::Refresh,
                    10.5,
                    reset_icon_color,
                )),
                "Reset",
                has_mesh,
                false,
                &palette,
                cx.listener(|this, _, _, cx| this.reset_camera(cx)),
            ))
            .child(render_3d_close_button(
                "viewer-3d-close",
                &palette,
                cx.listener(|this, _, _, cx| this.close(cx)),
            ));

        let toolbar = div()
            .h(px(VIEWER_3D_TOOLBAR_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(10.0))
            .bg(palette.bg_sidebar)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left)
            .child(controls);

        let body = if let Some(err) = &self.error {
            render_3d_placeholder("Unable to load 3D mesh", Some(err), &palette)
        } else if let Some(render_image) = &self.rendered {
            div()
                .id("viewer-3d-viewport")
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(palette.bg_base)
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, _| {
                        let mode = if event.modifiers.shift {
                            DragMode::Pan
                        } else {
                            DragMode::Orbit
                        };
                        this.drag = Some(ActiveDrag {
                            mode,
                            last_pos: event.position,
                        });
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &MouseDownEvent, _, _| {
                        this.drag = Some(ActiveDrag {
                            mode: DragMode::Pan,
                            last_pos: event.position,
                        });
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(|this, event: &MouseDownEvent, _, _| {
                        this.drag = Some(ActiveDrag {
                            mode: DragMode::Pan,
                            last_pos: event.position,
                        });
                    }),
                )
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    let Some(active) = this.drag else {
                        return;
                    };
                    if event.pressed_button.is_none() {
                        this.drag = None;
                        return;
                    }

                    let dx = f32::from(event.position.x - active.last_pos.x);
                    let dy = f32::from(event.position.y - active.last_pos.y);
                    if dx.abs() < 0.25 && dy.abs() < 0.25 {
                        return;
                    }

                    this.drag = Some(ActiveDrag {
                        mode: active.mode,
                        last_pos: event.position,
                    });

                    match active.mode {
                        DragMode::Orbit => {
                            this.camera.orbit(-dx * 0.0085, dy * 0.0085);
                        }
                        DragMode::Pan => {
                            let pan_step = this.camera.radius * 0.0022;
                            this.camera.pan(-dx * pan_step, dy * pan_step);
                        }
                    }

                    let dark = BeepPalette::current(cx).dark;
                    this.rerender_frame(dark);
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, _| {
                        this.drag = None;
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, _| {
                        this.drag = None;
                    }),
                )
                .on_mouse_up(
                    MouseButton::Right,
                    cx.listener(|this, _: &MouseUpEvent, _, _| {
                        this.drag = None;
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Right,
                    cx.listener(|this, _: &MouseUpEvent, _, _| {
                        this.drag = None;
                    }),
                )
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(|this, _: &MouseUpEvent, _, _| {
                        this.drag = None;
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Middle,
                    cx.listener(|this, _: &MouseUpEvent, _, _| {
                        this.drag = None;
                    }),
                )
                .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                    let Some(mesh) = &this.mesh else {
                        return;
                    };
                    let scroll_y = match event.delta {
                        ScrollDelta::Pixels(p) => f32::from(p.y) / 60.0,
                        ScrollDelta::Lines(p) => p.y,
                    };
                    if scroll_y.abs() < 0.005 {
                        return;
                    }

                    let factor = (-scroll_y * 0.12).exp();
                    let min_r = mesh.bounding_radius * 0.35;
                    let max_r = mesh.auto_fit_camera_radius * 12.0;
                    this.camera.zoom_by(factor, min_r, max_r);

                    let dark = BeepPalette::current(cx).dark;
                    this.rerender_frame(dark);
                    cx.notify();
                }))
                .child(img(render_image.clone()).size_full())
                .into_any_element()
        } else {
            render_3d_placeholder("No 3D mesh open", None, &palette)
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.bg_base)
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

fn render_3d_action_button(
    id: &'static str,
    leading_icon: Option<AnyElement>,
    label: &str,
    enabled: bool,
    active: bool,
    palette: &BeepPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = *palette;
    let mut btn = div()
        .id(ElementId::Name(SharedString::from(id)))
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.0));

    if let Some(icon) = leading_icon {
        btn = btn.child(icon);
    }
    btn = btn.child(SharedString::from(label.to_owned()));

    if enabled {
        let base_bg = if active {
            palette.bg_selected
        } else {
            palette.bg_surface
        };
        let base_border = if active {
            palette.border_strong
        } else {
            palette.border
        };
        let base_fg = if active { palette.fg } else { palette.muted };
        btn = btn
            .bg(base_bg)
            .border_color(base_border)
            .text_color(base_fg)
            .cursor_pointer()
            .hover(move |s| {
                s.bg(palette.bg_hover)
                    .border_color(palette.border_strong)
                    .text_color(palette.fg)
            })
            .on_click(on_click);
    } else {
        btn = btn
            .bg(palette.bg_sidebar)
            .border_color(palette.border.opacity(0.55))
            .text_color(palette.dim.opacity(0.45));
    }

    btn.into_any_element()
}

fn render_3d_close_button(
    id: &'static str,
    palette: &BeepPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = *palette;
    div()
        .id(ElementId::Name(SharedString::from(id)))
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(RADIUS_XS))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.border)
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover).border_color(palette.border_strong))
        .flex()
        .items_center()
        .justify_center()
        .on_click(on_click)
        .child(icons::render_glyph(UiGlyph::Close, 11.0, palette.muted))
        .into_any_element()
}

fn render_3d_placeholder(
    headline: &str,
    detail: Option<&str>,
    palette: &BeepPalette,
) -> AnyElement {
    let mut stack = div()
        .max_w(px(320.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .text_center()
                .child(SharedString::from(headline.to_owned())),
        );

    if let Some(msg) = detail.filter(|m| !m.is_empty()) {
        stack = stack.child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.0))
                .text_color(palette.dim)
                .text_center()
                .child(SharedString::from(msg.to_owned())),
        );
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(palette.bg_base)
        .p(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .child(stack)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::{
        OffscreenRenderer, OrbitCamera, RenderStyle, SceneLighting, VIEWER_3D_TOOLBAR_HEIGHT_PX,
        Viewer3dPane, linear_to_srgb_u8, load_mesh, load_obj_bytes, load_stl_bytes,
        render_mesh_software, srgb_channel_to_linear,
    };

    fn synthetic_ascii_stl_pyramid() -> Vec<u8> {
        // Off-center square-base pyramid spanning [10, 14] x [2, 5] x [-4, 0] with zeroed normals
        // so `load_stl_bytes` must synthesize unit normals from triangle edges.
        b"solid pyramid
          facet normal 0 0 0
            outer loop
              vertex 10 2 0
              vertex 14 2 0
              vertex 12 5 -2
            endloop
          endfacet
          facet normal 0 0 0
            outer loop
              vertex 14 2 0
              vertex 14 2 -4
              vertex 12 5 -2
            endloop
          endfacet
          facet normal 0 0 0
            outer loop
              vertex 14 2 -4
              vertex 10 2 -4
              vertex 12 5 -2
            endloop
          endfacet
          facet normal 0 0 0
            outer loop
              vertex 10 2 -4
              vertex 10 2 0
              vertex 12 5 -2
            endloop
          endfacet
        endsolid pyramid"
            .to_vec()
    }

    fn synthetic_obj_tetrahedron() -> Vec<u8> {
        // Off-center tetrahedron with no `vn` lines so smooth vertex normals are auto-computed.
        b"o tetra
          v 2.0 0.0 2.0
          v 6.0 0.0 2.0
          v 4.0 0.0 -2.0
          v 4.0 4.0 0.0
          f 1 2 4
          f 2 3 4
          f 3 1 4
          f 1 3 2
        "
        .to_vec()
    }

    #[test]
    fn loads_synthetic_stl_and_normalizes_bounds_and_normals() {
        assert_eq!(VIEWER_3D_TOOLBAR_HEIGHT_PX, 34.0);

        let stl = synthetic_ascii_stl_pyramid();
        let mesh = load_stl_bytes(&stl).expect("ASCII STL should parse");
        assert_eq!(mesh.triangle_count(), 4);
        assert_eq!(mesh.vertex_count(), 12);
        assert_eq!(mesh.bounds_min, Vec3::new(10.0, 2.0, -4.0));
        assert_eq!(mesh.bounds_max, Vec3::new(14.0, 5.0, 0.0));
        assert_eq!(mesh.center, Vec3::new(12.0, 3.5, -2.0));
        assert!(mesh.bounding_radius > 2.0);
        assert!(mesh.auto_fit_camera_radius > mesh.bounding_radius * 2.5);

        for v in &mesh.vertices {
            assert!(
                (v.normal.length() - 1.0).abs() < 1e-4,
                "expected unit normal, got {:?}",
                v.normal
            );
        }

        // Roundtrip binary STL through `stl_io::write_stl` and `load_mesh(path)`.
        let tmp = tempfile::Builder::new()
            .suffix(".stl")
            .tempfile()
            .expect("tempfile should create");
        let tris = [stl_io::Triangle {
            normal: stl_io::Normal::new([0.0, 0.0, 1.0]),
            vertices: [
                stl_io::Vertex::new([-1.0, -1.0, 0.0]),
                stl_io::Vertex::new([1.0, -1.0, 0.0]),
                stl_io::Vertex::new([0.0, 1.0, 0.0]),
            ],
        }];
        let mut out_file = tmp.reopen().expect("reopen tempfile");
        stl_io::write_stl(&mut out_file, tris.iter()).expect("write binary STL");

        let disk_mesh = load_mesh(tmp.path()).expect("load_mesh should load binary .stl");
        assert_eq!(disk_mesh.triangle_count(), 1);
        assert_eq!(disk_mesh.center, Vec3::ZERO);
    }

    #[test]
    fn loads_synthetic_obj_and_renders_via_software_and_offscreen_renderer() {
        let obj = synthetic_obj_tetrahedron();
        let mesh = load_obj_bytes(&obj).expect("synthetic OBJ should parse");
        assert_eq!(mesh.vertex_count(), 4);
        assert_eq!(mesh.triangle_count(), 4);
        // A tetrahedron has 6 unique undirected edges -> 12 wireframe indices.
        assert_eq!(mesh.wireframe_indices.len(), 12);
        assert_eq!(mesh.bounds_min, Vec3::new(2.0, 0.0, -2.0));
        assert_eq!(mesh.bounds_max, Vec3::new(6.0, 4.0, 2.0));
        assert_eq!(mesh.center, Vec3::new(4.0, 2.0, 0.0));

        for v in &mesh.vertices {
            assert!((v.normal.length() - 1.0).abs() < 1e-4);
        }

        // Verify disk `.obj` dispatch through `load_mesh`.
        let tmp = tempfile::Builder::new()
            .suffix(".obj")
            .tempfile()
            .expect("tempfile should create");
        std::fs::write(tmp.path(), &obj).expect("write temp .obj");
        let from_disk = load_mesh(tmp.path()).expect("load_mesh should load .obj");
        assert_eq!(from_disk.triangle_count(), 4);

        let camera = OrbitCamera::for_mesh(&mesh);

        // 1. Explicit software z-buffer rasterizer (shaded + wireframe).
        let sw_shaded = render_mesh_software(&mesh, &camera, RenderStyle::Shaded, 160, 120, true)
            .expect("software shaded render should succeed");
        let sw_bytes = sw_shaded.as_bytes(0).expect("shaded bytes");
        assert_eq!(sw_bytes.len(), 160 * 120 * 4);
        let non_bg_shaded = sw_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0..3] != [0x11, 0x10, 0x0F])
            .count();
        assert!(
            non_bg_shaded > 100,
            "expected visible shaded tetrahedron pixels, got {non_bg_shaded}"
        );

        let sw_wire = render_mesh_software(&mesh, &camera, RenderStyle::Wireframe, 160, 120, true)
            .expect("software wireframe render should succeed");
        let wire_bytes = sw_wire.as_bytes(0).expect("wireframe bytes");
        let non_bg_wire = wire_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0..3] != [0x11, 0x10, 0x0F])
            .count();
        assert!(
            non_bg_wire > 20 && non_bg_wire < non_bg_shaded,
            "wireframe should paint edges only (wire={non_bg_wire}, shaded={non_bg_shaded})"
        );

        // 2. Primary `OffscreenRenderer` (`wgpu` when adapter exists, software fallback otherwise).
        let mut renderer = OffscreenRenderer::new();
        let out_a = renderer
            .render(&mesh, &camera, RenderStyle::Shaded, 160, 120, true)
            .expect("offscreen render should succeed");
        let bytes_a = out_a.as_bytes(0).expect("offscreen frame bytes").to_vec();
        // Top-left corner pixel must clear seamlessly to Beep's `#0f1011` (`[17, 16, 15, 255]` BGRA8).
        assert_eq!(
            &bytes_a[0..4],
            &[0x11, 0x10, 0x0F, 0xFF],
            "dark offscreen clear pixel must match #0f1011 BGRA8"
        );
        let lit_pixels = bytes_a
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 0x20 || px[1] > 0x20 || px[2] > 0x20)
            .count();
        assert!(
            lit_pixels > 100,
            "offscreen render should contain lit mesh pixels"
        );

        let out_light = renderer
            .render(&mesh, &camera, RenderStyle::Shaded, 160, 120, false)
            .expect("light offscreen render should succeed");
        let bytes_light = out_light.as_bytes(0).expect("light offscreen frame bytes");
        assert_eq!(
            &bytes_light[0..4],
            &[0xFA, 0xFA, 0xFA, 0xFF],
            "light offscreen clear pixel must match #fafafa BGRA8"
        );

        // Orbiting camera must produce a different frame.
        let mut orbited = camera;
        orbited.orbit(0.9, -0.35);
        let out_b = renderer
            .render(&mesh, &orbited, RenderStyle::Shaded, 160, 120, true)
            .expect("orbited render should succeed");
        assert_ne!(bytes_a, out_b.as_bytes(0).expect("orbited bytes"));

        let pane = Viewer3dPane::from_mesh("tetra.obj", mesh);
        assert!(pane.is_open());
        assert!(pane.rendered_image().is_some());
    }

    #[test]
    fn iec_srgb_clear_colors_match_beep_canvas_tokens_exactly() {
        for byte in 0..=u8::MAX {
            let lin = srgb_channel_to_linear(f32::from(byte) / 255.0);
            assert_eq!(linear_to_srgb_u8(lin), byte);
        }

        let dark = SceneLighting::for_mode(true);
        assert_eq!(dark.clear_srgb_bgra, [0x11, 0x10, 0x0F, 0xFF]);
        assert!((dark.clear_linear.x - 0.0048).abs() < 1e-4);
        assert!((dark.clear_linear.y - 0.0052).abs() < 1e-4);
        assert!((dark.clear_linear.z - 0.0056).abs() < 1e-4);

        let light = SceneLighting::for_mode(false);
        assert_eq!(light.clear_srgb_bgra, [0xFA, 0xFA, 0xFA, 0xFF]);
    }
}
