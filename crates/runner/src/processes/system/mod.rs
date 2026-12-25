//! What only Linux has, and what of it has no safe form.

#[ cfg( target_os = "linux" ) ]
mod linux;
#[ cfg( target_os = "linux" ) ]
pub use self::linux::*;

#[ cfg( not( target_os = "linux" ) ) ]
mod other;
#[ cfg( not( target_os = "linux" ) ) ]
pub use self::other::*;

/// The three users of a process: whom it is of, whom it acts as, and whom it can go back to.
#[ derive( Clone , Copy , Debug ) ]
pub struct Users {
	pub real: u32 ,
	pub acting: u32 ,
	pub saved: u32 ,
}

impl Users {
	/// One that is the same user in every way.
	#[ must_use ]
	pub fn only( user: u32 ) -> Self {
		Self { real: user , acting: user , saved: user }
	}
}
