# leptoskit_gpu

Shared GPU substrate for leptoskit: one process-wide `wgpu::Device` and `wgpu::Queue`, automatic `RenderTier::{Modern, Compat}` capability probing, surface configuration and alpha-mode selection, runtime MSAA probing, and device-lost recovery shared across `leptoskit_canvas`, `leptoskit_3d`, `leptoskit_rive`, and `leptoskit_game`.
