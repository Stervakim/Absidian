//! Launch overrides for the four gameplay cameras and visible map radius.
//! Matches the units in PengVIn settings (9293224623de). Read at startup.
#[derive(Debug, Default, PartialEq, Clone, Copy)]
pub(super) struct Angles {
    pub first_foot: Option<u8>,
    pub first_vehicle: Option<u8>,
    pub third_foot: Option<u8>,
    pub third_vehicle: Option<u8>,
}

fn angle(input: &str) -> Option<u8> {
    input
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|n| (60..=130).contains(n))
}

fn zoom(input: &str) -> u8 {
    input
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|n| (1..=10).contains(n))
        .unwrap_or(5)
}

impl Angles {
    pub fn from_env() -> Self {
        Self::read(|key| std::env::var(key).ok())
    }

    fn read(value: impl Fn(&str) -> Option<String>) -> Self {
        let get = |key| value(key).as_deref().and_then(angle);
        Self {
            first_foot: get("LARP_FOV_FIRST_PERSON_FOOT"),
            first_vehicle: get("LARP_FOV_FIRST_PERSON_VEHICLE"),
            third_foot: get("LARP_FOV_THIRD_PERSON_FOOT"),
            third_vehicle: get("LARP_FOV_THIRD_PERSON_VEHICLE"),
        }
    }
}

pub(super) fn minimap_zoom() -> u8 {
    std::env::var("LARP_MINIMAP_ZOOM")
        .as_deref()
        .map(zoom)
        .unwrap_or(5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_independent_and_bad_angles_leave_the_old_setting() {
        let angles = Angles::read(|key| match key {
            "LARP_FOV_FIRST_PERSON_FOOT" => Some("60".into()),
            "LARP_FOV_FIRST_PERSON_VEHICLE" => Some(" 72 ".into()),
            "LARP_FOV_THIRD_PERSON_FOOT" => Some("109".into()),
            "LARP_FOV_THIRD_PERSON_VEHICLE" => Some("130".into()),
            _ => None,
        });
        assert_eq!(
            angles,
            Angles {
                first_foot: Some(60),
                first_vehicle: Some(72),
                third_foot: Some(109),
                third_vehicle: Some(130),
            }
        );
        assert_eq!(Angles::read(|_| None), Angles::default());
        for v in ["0", "59", "-6", "131", "60.5", "NaN", "300", ""] {
            assert_eq!(Angles::read(|_| Some(v.into())), Angles::default());
        }
    }

    #[test]
    fn minimap_out_of_range_uses_normal_zoom() {
        for v in 1..=10 {
            assert_eq!(zoom(&v.to_string()), v);
        }
        for v in ["", "-1", "0", "11", "5.5", "999"] {
            assert_eq!(zoom(v), 5);
        }
    }
}
