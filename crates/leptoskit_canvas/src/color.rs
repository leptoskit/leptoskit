//! Perceptual colour space conversions (`sRGB`, linear `sRGB`, `OKLab`,
//! `OKLCH`) used when interpolating gradient stops and mesh gradients.

use std::f32::consts::TAU;

use crate::model::Color;
use crate::model::ColorSpace;

/// Decodes one sRGB channel in `[0, 1]` to linear light.
#[must_use]
pub fn srgb_channel_to_linear(channel: f32) -> f32 {
	let c = channel.clamp(0.0, 1.0);
	if c <= 0.04045 {
		c / 12.92
	} else {
		((c + 0.055) / 1.055).powf(2.4)
	}
}

/// Encodes one linear-light channel in `[0, 1]` to sRGB.
#[must_use]
pub fn linear_channel_to_srgb(channel: f32) -> f32 {
	let c = channel.clamp(0.0, 1.0);
	if c <= 0.003_130_8 {
		c * 12.92
	} else {
		1.055 * c.powf(1.0 / 2.4) - 0.055
	}
}

/// Converts sRGB `[r, g, b]` to Björn Ottosson's perceptual `OKLab` `[L, a, b]`.
#[must_use]
pub fn srgb_to_oklab(red: f32, green: f32, blue: f32) -> [f32; 3] {
	let lr = srgb_channel_to_linear(red);
	let lg = srgb_channel_to_linear(green);
	let lb = srgb_channel_to_linear(blue);

	let l_cone = (0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb).cbrt();
	let m_cone = (0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb).cbrt();
	let s_cone = (0.088_302_46 * lr + 0.281_718_85 * lg + 0.629_978_7 * lb).cbrt();

	[
		0.210_454_26 * l_cone + 0.793_617_8 * m_cone - 0.004_072_047 * s_cone,
		1.977_998_5 * l_cone - 2.428_592_2 * m_cone + 0.450_593_7 * s_cone,
		0.025_904_037 * l_cone + 0.782_771_77 * m_cone - 0.808_675_77 * s_cone,
	]
}

/// Converts `OKLab` `[L, a, b]` back to clamped sRGB `[r, g, b]`.
#[must_use]
pub fn oklab_to_srgb(lightness: f32, axis_a: f32, axis_b: f32) -> [f32; 3] {
	let l_cone = lightness + 0.396_337_78 * axis_a + 0.215_803_76 * axis_b;
	let m_cone = lightness - 0.105_561_346 * axis_a - 0.063_854_17 * axis_b;
	let s_cone = lightness - 0.089_484_18 * axis_a - 1.291_485_5 * axis_b;

	let l3 = l_cone * l_cone * l_cone;
	let m3 = m_cone * m_cone * m_cone;
	let s3 = s_cone * s_cone * s_cone;

	let red = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
	let green = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
	let blue = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;

	[
		linear_channel_to_srgb(red),
		linear_channel_to_srgb(green),
		linear_channel_to_srgb(blue),
	]
}

/// Interpolates two straight-alpha sRGB colours in `space` and returns
/// premultiplied sRGB `[r, g, b, a]` ready for the GPU.
#[must_use]
pub fn mix_premultiplied(from: Color, to: Color, factor: f32, space: ColorSpace) -> [f32; 4] {
	let factor = factor.clamp(0.0, 1.0);
	match space {
		ColorSpace::Srgb => {
			let pa = from.premultiplied();
			let pb = to.premultiplied();
			std::array::from_fn(|i| pa[i] + (pb[i] - pa[i]) * factor)
		}
		ColorSpace::LinearSrgb => {
			let alpha = from.a + (to.a - from.a) * factor;
			if alpha <= 1e-6 {
				return [0.0; 4];
			}
			let la = [
				srgb_channel_to_linear(from.r) * from.a,
				srgb_channel_to_linear(from.g) * from.a,
				srgb_channel_to_linear(from.b) * from.a,
			];
			let lb = [
				srgb_channel_to_linear(to.r) * to.a,
				srgb_channel_to_linear(to.g) * to.a,
				srgb_channel_to_linear(to.b) * to.a,
			];
			let red = linear_channel_to_srgb((la[0] + (lb[0] - la[0]) * factor) / alpha);
			let green = linear_channel_to_srgb((la[1] + (lb[1] - la[1]) * factor) / alpha);
			let blue = linear_channel_to_srgb((la[2] + (lb[2] - la[2]) * factor) / alpha);
			[red * alpha, green * alpha, blue * alpha, alpha]
		}
		ColorSpace::Oklab => {
			let alpha = from.a + (to.a - from.a) * factor;
			if alpha <= 1e-6 {
				return [0.0; 4];
			}
			let oa = srgb_to_oklab(from.r, from.g, from.b);
			let ob = srgb_to_oklab(to.r, to.g, to.b);
			let lightness = (oa[0] * from.a + (ob[0] * to.a - oa[0] * from.a) * factor) / alpha;
			let ca = (oa[1] * from.a + (ob[1] * to.a - oa[1] * from.a) * factor) / alpha;
			let cb = (oa[2] * from.a + (ob[2] * to.a - oa[2] * from.a) * factor) / alpha;
			let [red, green, blue] = oklab_to_srgb(lightness, ca, cb);
			[red * alpha, green * alpha, blue * alpha, alpha]
		}
		ColorSpace::Oklch => {
			let alpha = from.a + (to.a - from.a) * factor;
			if alpha <= 1e-6 {
				return [0.0; 4];
			}
			let oa = srgb_to_oklab(from.r, from.g, from.b);
			let ob = srgb_to_oklab(to.r, to.g, to.b);
			let ca = oa[1].hypot(oa[2]);
			let cb = ob[1].hypot(ob[2]);
			let ha = oa[2].atan2(oa[1]);
			let hb = ob[2].atan2(ob[1]);

			let lightness = oa[0] + (ob[0] - oa[0]) * factor;
			let chroma = ca + (cb - ca) * factor;
			// Powerless hue handling for near-achromatic colours + shorter-arc hue.
			let hue = if ca < 1e-4 {
				hb
			} else if cb < 1e-4 {
				ha
			} else {
				let mut dh = (hb - ha).rem_euclid(TAU);
				if dh > std::f32::consts::PI {
					dh -= TAU;
				}
				ha + dh * factor
			};
			let [red, green, blue] =
				oklab_to_srgb(lightness, chroma * hue.cos(), chroma * hue.sin());
			[red * alpha, green * alpha, blue * alpha, alpha]
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn oklab_round_trips_primary_and_mid_colours() {
		for color in [
			Color::rgb8(255, 0, 0),
			Color::rgb8(0, 255, 0),
			Color::rgb8(0, 0, 255),
			Color::rgb8(37, 99, 235),
			Color::WHITE,
			Color::BLACK,
		] {
			let lab = srgb_to_oklab(color.r, color.g, color.b);
			let [r, g, b] = oklab_to_srgb(lab[0], lab[1], lab[2]);
			assert!((r - color.r).abs() < 1e-3, "{color:?} -> {r}");
			assert!((g - color.g).abs() < 1e-3, "{color:?} -> {g}");
			assert!((b - color.b).abs() < 1e-3, "{color:?} -> {b}");
		}
	}

	#[test]
	fn oklch_avoids_muddy_midpoint_between_red_and_blue() {
		let srgb = mix_premultiplied(
			Color::rgb8(255, 0, 0),
			Color::rgb8(0, 0, 255),
			0.5,
			ColorSpace::Srgb,
		);
		let oklch = mix_premultiplied(
			Color::rgb8(255, 0, 0),
			Color::rgb8(0, 0, 255),
			0.5,
			ColorSpace::Oklch,
		);
		// OKLCH keeps high chroma (vivid magenta/purple) instead of dark muddy (0.5, 0, 0.5).
		assert!(
			oklch[0] > srgb[0] + 0.1 || oklch[2] > srgb[2] + 0.1,
			"{srgb:?} vs {oklch:?}"
		);
	}
}
