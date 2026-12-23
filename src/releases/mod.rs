//! How new versions of lambdas come to life. So far: their images.

mod build;
mod images;
#[ cfg( test ) ]
mod tests;

pub use build::{ Builder , Report , Settings };
pub use images::Images;
