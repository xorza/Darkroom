//! [`ColorBalance`]: the sensor's unequal color response taken out of a linear image.

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::rgb::Rgb;
use crate::image_ops::error::OpError;

/// Multiply the channels of a linear image so an object of the light's own white is neutral. No-op
/// on mono.
///
/// Run after background extraction, which removes a sky the gains would scale, and before
/// [`NeutralizeBg`](crate::NeutralizeBg), which then shifts what is left of it: together they give
/// each channel `gain·x + offset`, as Siril's color calibration does. The gains are divided by
/// their greatest, so no sample passes the white it was under. A star clipped in every channel
/// takes the color of the gains, as its own is lost.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColorBalance {
    /// The camera's own balance, as the image's header states it.
    Camera,
    Gains {
        red: f32,
        green: f32,
        blue: f32,
    },
}

impl ColorBalance {
    /// Balance `image` in place; a no-op on mono. Its header then states a balance of 1, as its
    /// samples hold theirs.
    ///
    /// # Errors
    /// [`OpError::Config`] when a gain is not a positive number; [`OpError::NoCameraBalance`] when
    /// [`Self::Camera`] meets a color image whose header states none. The image is unchanged on
    /// error.
    pub fn apply(&self, image: &mut LinearImage) -> Result<(), OpError> {
        self.validate()?;
        if !image.is_rgb() {
            return Ok(());
        }
        let gains = self.gains(&image.metadata.header)?;
        let greatest = gains.r.max(gains.g).max(gains.b);
        let gains = Rgb {
            r: gains.r / greatest,
            g: gains.g / greatest,
            b: gains.b / greatest,
        };
        image.map_rgb(Edit::Rescales, move |px| Rgb {
            r: px.r * gains.r,
            g: px.g * gains.g,
            b: px.b * gains.b,
        });
        image.metadata.header.camera_white_balance = Some([1.0; 4]);
        Ok(())
    }

    fn gains(self, header: &ObservationHeader) -> Result<Rgb, OpError> {
        match self {
            Self::Gains { red, green, blue } => Ok(Rgb {
                r: red,
                g: green,
                b: blue,
            }),
            // The second green is one with the first in a demosaiced image.
            Self::Camera => header
                .camera_white_balance
                .map(|[r, g, b, _]| Rgb { r, g, b })
                .ok_or(OpError::NoCameraBalance),
        }
    }

    fn validate(self) -> Result<(), InvalidConfigField> {
        let Self::Gains { red, green, blue } = self else {
            return Ok(());
        };
        for (name, gain) in [
            ("color balance red", red),
            ("color balance green", green),
            ("color balance blue", blue),
        ] {
            ConfigField::new(name, gain).finite_and("finite and positive", |value| value > 0.0)?;
        }
        Ok(())
    }
}
