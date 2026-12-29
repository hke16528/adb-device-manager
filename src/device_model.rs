pub(crate) fn normalize(model: &str) -> String {
	let model = model.trim();

	if let Some((prefix, suffix)) = model.split_once(['_', '-', ' '])
		&& prefix.eq_ignore_ascii_case("SM")
		&& !suffix.is_empty()
		&& suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
	{
		return format!("SM-{}", suffix.to_ascii_uppercase());
	}

	model.replace('_', " ")
}

pub(crate) fn known_product_name(model: &str) -> Option<&'static str> {
	match model {
		"SM-S908N" => Some("갤럭시 S22 Ultra"),
		"SM-S926N" => Some("갤럭시 S24+"),
		"SM-T510" => Some("갤럭시 탭 A 10.1 (2019)"),
		_ => None,
	}
}

pub(crate) fn parse_product_name(output: &str) -> Option<String> {
	output
		.lines()
		.map(str::trim)
		.find(|name| {
			!name.is_empty()
				&& name.chars().count() <= 80
				&& name.chars().all(|character| !character.is_control())
				&& name.chars().any(char::is_alphanumeric)
		})
		.map(str::to_owned)
}

pub(crate) fn distinct_model<'a>(
	model: Option<&'a str>,
	product_name: Option<&str>,
) -> Option<&'a str> {
	model.filter(|model| {
		product_name.is_none_or(|name| {
			let name = name.to_ascii_lowercase();
			let normalized = model.to_ascii_lowercase();

			!name.contains(&normalized)
				&& !name.contains(&normalized.replace('-', " "))
				&& !name.contains(&normalized.replace('-', "_"))
		})
	})
}

#[cfg(test)]
mod tests {
	use super::{distinct_model, known_product_name, normalize, parse_product_name};

	#[test]
	fn shows_normalized_samsung_model_and_product_name() {
		for (raw, canonical, name) in [
			("SM_S908N", "SM-S908N", "갤럭시 S22 Ultra"),
			("SM S926N", "SM-S926N", "갤럭시 S24+"),
			("sm-t510", "SM-T510", "갤럭시 탭 A 10.1 (2019)"),
		] {
			assert_eq!(normalize(raw), canonical);
			assert_eq!(known_product_name(canonical), Some(name));
			assert_eq!(distinct_model(Some(canonical), Some(name)), Some(canonical));
		}

		assert_eq!(normalize("Pixel_8"), "Pixel 8");
		assert_eq!(
			distinct_model(Some("SM-S926N"), Some("Galaxy S24+ (SM_S926N)")),
			None
		);
	}

	#[test]
	fn accepts_first_nonempty_public_product_name() {
		assert_eq!(
			parse_product_name("\n\r\n  Pixel 8 Pro \r\nOther\r\n").as_deref(),
			Some("Pixel 8 Pro")
		);
		assert_eq!(parse_product_name(" \r\n\n"), None);
	}
}
