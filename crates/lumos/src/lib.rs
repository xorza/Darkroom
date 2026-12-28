//! Lumos: astronomical image processing.
//!
//! The pipeline stages, in the order a set of sub-exposures passes through them:
//!
//! - RAW and FITS decode into linear planar images ([`LinearImage`], [`CfaImage`]).
//! - Master dark, flat and bias, defect maps, and per-frame calibration ([`CalibrationMasters`]).
//! - Sub-pixel star detection that feeds registration ([`StarDetector`]).
//! - Star-pattern alignment and the warp into a common frame ([`Registrar::register`],
//!   [`WarpConfig::warp`]).
//! - Statistical per-pixel combination, with rejection, normalization and weighting
//!   ([`StackConfig`]).
//! - Fruchter & Hook variable-pixel reconstruction of dithered sets ([`DrizzleConfig`]).
//! - End-to-end runs ([`AlignStackConfig`]).
//! - Non-linear operations on the stacked master, strictly after the linear stages ([`Stretch`],
//!   [`Denoise`] and the others).
//!
//! What the stages share: RAM and memory-mapped frame storage, the plan that keeps a run inside
//! its memory, the combined image and the per-pixel planes beside it ([`StackProduct`]), and
//! the progress and cancel a caller follows and stops a run by ([`ProgressMonitor`]).
//!
//! # Quick Start
//!
//! ```no_run
//! use lumos::{LoadCtx, StarDetectionConfig, StarDetector};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let image = LoadCtx::default().linear("linear_light_001.fits")?;
//!
//! let config = StarDetectionConfig::default();
//! let mut detector = StarDetector::checked(config)?;
//! let result = detector.detect(&image);
//!
//! println!("Found {} stars", result.stars.len());
//! # Ok(())
//! # }
//! ```

mod bg_mesh;
mod bit_buffer2;
mod calibration;
mod combine;
mod config_field;
mod drizzle;
mod error;
mod fnv1a;
mod frame;
mod frame_store;
mod image;
mod image_ops;
mod ingest;
mod io;
mod math;
mod memory;
mod noise;
mod pipeline;
mod progress;
mod recycled;
mod registration;
mod scratch_pool;
mod stack_product;
mod star_detection;
mod unsafe_send_ptr;

pub use error::InvalidConfigField;

pub use progress::progress_callback::ProgressCallback;
pub use progress::progress_monitor::ProgressMonitor;
pub use progress::stacking_progress::{StackingProgress, StackingStage};

pub use image::cfa::bayer_pattern::BayerPattern;
pub use image::cfa::cfa_color::CfaColor;
pub use image::cfa::cfa_image::CfaImage;
pub use image::cfa::cfa_type::CfaType;
pub use image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
pub use image::cfa::mosaic::Mosaic;
pub use image::cfa::mosaic_plane::MosaicPlane;
pub use image::cfa::per_color::PerColor;
pub use image::cfa::xtrans_pattern::XTransPattern;
pub use image::error::{FrameDescError, FrameDescMismatch, XTransPatternError};
pub use image::flags::flag_counts::FlagCounts;
pub use image::flags::pixel_flags::PixelFlags;
pub use image::flags::quality_flags::QualityFlags;
pub use image::flat_gain::FlatGain;
pub use image::flat_gain::frame_gain::FrameGain;
pub use image::frame::{Frame, FrameParts, Samples};
pub use image::frame_desc;
pub use image::linear_image::LinearImage;
pub use image::metadata::bg_split::BgSplit;
pub use image::metadata::calibration_state::CalibrationState;
pub use image::metadata::dark_comparison::DarkComparison;
pub use image::metadata::derived_facts::DerivedFacts;
pub use image::metadata::fits_checksum_provenance::{FitsChecksumProvenance, FitsChecksumState};
pub use image::metadata::fits_transfer_provenance::{FitsHduProvenance, FitsTransferProvenance};
pub use image::metadata::image_metadata::ImageMetadata;
pub use image::metadata::image_provenance::{
    ColorProvenance, DemosaicProvenance, ImageProvenance, RasterTransfer, RowOrder,
    SourceProvenance,
};
pub use image::metadata::mosaic_noise::MosaicNoise;
pub use image::metadata::observation_header::ObservationHeader;
pub use image::metadata::sample_domain::{DomainMap, Pedestal, SampleDomain, ScaleOrigin};
pub use image::metadata::stack_record::StackRecord;
pub use image::metadata::temperature_difference::TemperatureDifference;
pub use image::metadata::temperature_source::TemperatureSource;
pub use image::metadata::unverified_conditions::UnverifiedConditions;
pub use image::quality_map::QualityMap;

pub use frame::capture_condition::CaptureCondition;
pub use frame::error::{ConditionMismatch, SettingMismatch};
pub use frame::frame_plane::FramePlane;

pub use io::allocation::Unallocatable;
pub use io::decode_config::DecodeConfig;
pub use io::error::{
    ImageError, LoadError, RasterLoadError, ScaleRefusal, ScientificRefusal, WriteError,
};
pub use io::fits::error::{FitsAllocation, FitsLoadError, FitsRefusal};
pub use io::fits::fits_load_config::{
    FitsChecksumPolicy, FitsCubeInterpretation, FitsDataMax, FitsHduSelector, FitsLoadConfig,
    UndeclaredCfa,
};
pub use io::fits::lumos_extension::LumosExtension;
pub use io::input_format::{CFA_EXTENSIONS, PREVIEW_IMAGE_EXTENSIONS, RAW_EXTENSIONS};
pub use io::load_ctx::LoadCtx;
pub use io::null_policy::{NullPolicy, NullSamples};
pub use io::raw::error::{BlackLevelError, RawError, RawScanError};
pub use io::raw::raw_files::raw_files;
pub use io::sample_scale::FloatScale;

pub use frame_store::error::FrameStoreError;

pub use stack_product::StackProduct;
pub use stack_product::coverage::Coverage;
pub use stack_product::fits::error::{ProductError, ProductRefusal};
pub use stack_product::quality_planes::QualityPlanes;
pub use stack_product::run_report::{
    CalibrationReport, CombineReport, DrizzleReport, MemoryReport, RunReport,
};
pub use stack_product::weight_plane::{WeightKind, WeightPlane};

pub use ingest::error::AdmissionError;
pub use ingest::ingest_config::IngestConfig;

pub use star_detection::roundness::Roundness;
pub use star_detection::star::Star;
pub use star_detection::star_detection_config::StarDetectionConfig;
pub use star_detection::star_detection_config::bg_config::{BgConfig, IterativeRefinement};
pub use star_detection::star_detection_config::extraction_config::{
    Connectivity, Deblend, ExtractionConfig,
};
pub use star_detection::star_detection_config::filter_config::FilterConfig;
pub use star_detection::star_detection_config::fwhm_config::{FwhmConfig, FwhmMode};
pub use star_detection::star_detection_config::measurement_config::{
    CentroidMethod, LocalBgMethod, MeasurementConfig,
};
pub use star_detection::star_detector::StarDetector;
pub use star_detection::star_detector::detection_result::{
    DetectionDiagnostics, DetectionResult, FwhmSource, QualityFilterDiagnostics,
};

pub use image_ops::color_calibration::color_balance::ColorBalance;
pub use image_ops::color_calibration::neutralize_bg::NeutralizeBg;
pub use image_ops::color_calibration::scnr::{Scnr, ScnrProtection};
pub use image_ops::denoise::{Denoise, Threshold};
#[cfg(feature = "ml")]
pub use image_ops::error::MlError;
pub use image_ops::error::OpError;
pub use image_ops::extract_bg::{BgMode, ExtractBg};
pub use image_ops::hdr::Hdr;
pub use image_ops::local_contrast::LocalContrast;
#[cfg(feature = "ml")]
pub use image_ops::ml::backend::OnnxModel;
#[cfg(feature = "ml")]
pub use image_ops::ml::ml_denoise::MlDenoise;
#[cfg(feature = "ml")]
pub use image_ops::ml::onnx_runtime::OnnxRuntime;
#[cfg(feature = "ml")]
pub use image_ops::ml::remove_stars::{RemoveStars, StarRemovalResult};
pub use image_ops::stretch::{AutoStretch, ChannelCurves, ColorMode, Stretch, StretchMethod};

pub use registration::distortion::sip::sip_order::SipOrder;
pub use registration::distortion::sip::{SipConfig, SipPolynomial};
pub use registration::error::{
    FailedModel, ModelFailure, RansacFailure, RegistrationCatalog, RegistrationError, StarField,
};
pub use registration::match_idxs::MatchIdxs;
pub use registration::ransac::ransac_config::{RansacConfig, ScaleRange};
pub use registration::reference_catalog::ReferenceCatalog;
pub use registration::registrar::Registrar;
pub use registration::registration_config::{
    MAX_STARS, RegistrationConfig, RegistrationMatchingConfig,
};
pub use registration::registration_result::{RegistrationResult, StarMatch};
pub use registration::resample::WarpResult;
pub use registration::resample::warp_config::{InterpolationMethod, Ringing, WarpConfig};
pub use registration::transform::linear_model::LinearModel;
pub use registration::transform::local_geometry::LocalGeometry;
pub use registration::transform::{Transform, TransformType};
pub use registration::transform_model::{ModelChoice, TransformModel};
pub use registration::triangle::triangle_config::TriangleConfig;
pub use registration::warp_transform::WarpTransform;
pub use registration::warp_transform::inverse_warp::InverseWarp;

pub use combine::error::StackError;
pub use combine::normalization::Normalization;
pub use combine::rejection::Rejection;
pub use combine::rejection::gesd_config::GesdConfig;
pub use combine::rejection::rejection_scale::RejectionScale;
pub use combine::rejection::sigma_bounds::SigmaBounds;
pub use combine::rejection::sigma_clip_config::SigmaClipConfig;
pub use combine::rejection::trim_config::{TrimBounds, TrimConfig};
pub use combine::rejection::winsorized_clip_config::WinsorizedClipConfig;
pub use combine::stack_config::StackConfig;
pub use combine::stack_config::combine::Combine;
pub use combine::stack_config::small_n::{Fallback, SmallN};
pub use combine::stack_config::trail_growth::TrailGrowth;
pub use combine::stack_config::weighting::Weighting;
pub use combine::stack_frame::StackFrame;

pub use calibration::bundle::error::{BundleError, DefectTableError};
pub use calibration::calibration_component::CalibrationComponent;
pub use calibration::calibration_masters::CalibrationMasters;
pub use calibration::calibration_outcome::{CalibrationOutcome, DarkOutcome};
pub use calibration::calibration_set::CalibrationSet;
pub use calibration::cosmic_ray::cosmic_ray_config::{CosmicRayConfig, NoiseEstimation};
pub use calibration::cosmic_ray::error::CosmicRayError;
pub use calibration::dark_scale::{DarkScale, DarkScaleSource};
pub use calibration::defect_map::defect_summary::{ColorDefects, DefectSummary};
pub use calibration::defect_map::sigma_threshold::SigmaThreshold;
pub use calibration::error::{
    CalibrationError, MasterBuildError, MasterMismatch, MasterStackError, SubtractionError,
};
pub use calibration::master_build::MastersConfig;
pub use calibration::master_cache::{MasterCache, MasterKey, MasterSlot};
pub use calibration::master_role::MasterRole;
pub use calibration::subtraction::SubtractionTarget;

pub use drizzle::blot_rejection::{BlotBand, BlotRejection};
pub use drizzle::drizzle_config::DrizzleConfig;
pub use drizzle::drizzle_frame::DrizzleFrame;
pub use drizzle::drizzle_sampling::{DrizzleSampling, DrizzleScale, DropShape, Pixfrac};
pub use drizzle::error::DrizzleError;
pub use drizzle::registered_pass::RegisteredPass;

pub use pipeline::align_stack_config::AlignStackConfig;
pub use pipeline::align_stack_result::{AlignStackResult, LightOutcome};
pub use pipeline::anchor::Anchor;
pub use pipeline::calibrated_lights::{CalibratedLights, LightGroup};
pub use pipeline::drop_reason::{DropReason, FilterMeasure};
pub use pipeline::error::{AlignStackConfigError, AlignStackError};
pub use pipeline::frame_filter::FrameFilter;
pub use pipeline::frame_registration::FrameRegistration;
pub use pipeline::framing::Framing;
pub use pipeline::reference::Reference;

#[cfg(feature = "internals")]
pub mod bench;

#[cfg(feature = "internals")]
pub mod internals;
