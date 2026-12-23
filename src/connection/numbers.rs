/// How far requests can overtake each other.
const WINDOW: u64 = 1024;
const WORDS: usize = 16;

/// Which message numbers of one connection were used. It remembers the highest one
/// and the 1,024 before it. Anything older counts as used.
#[ derive( Clone , Debug , Default ) ]
pub( super ) struct Numbers {
	/// There is no number 0, so this means none yet.
	highest: u64 ,
	/// One bit for each of the ones before it, at the place of its number in a circle.
	used: [ u64; WORDS ] ,
}

impl Numbers {
	/// Marks a number as used, or gives false if it was already.
	pub fn take( &mut self , number: u64 ) -> bool {
		if self.is_used( number ) {
			return false;
		}
		if number > self.highest {
			self.mark( self.highest , true );
			// The places in between still have the marks of numbers that are too old now.
			for skipped in ( self.highest + 1..number ).rev().take( WORDS * 64 ) {
				self.mark( skipped , false );
			}
			self.highest = number;
		} else {
			self.mark( number , true );
		}
		true
	}

	pub fn is_used( &self , number: u64 ) -> bool {
		if number > self.highest {
			return false;
		}
		let ( word , bit ) = place( number );
		let before = self.highest - number;
		number == 0 || before == 0 || before > WINDOW || self.used[ word ] & bit != 0
	}

	/// Whether there is any.
	pub fn is_empty( &self ) -> bool {
		self.highest == 0
	}

	fn mark( &mut self , number: u64 , used: bool ) {
		let ( word , bit ) = place( number );
		if used {
			self.used[ word ] |= bit;
		} else {
			self.used[ word ] &= !bit;
		}
	}
}

/// The word and the bit in it.
fn place( number: u64 ) -> ( usize , u64 ) {
	let at = number % WINDOW;
	( usize::try_from( at / 64 ).expect( "it is below 16" ) , 1 << ( at % 64 ) )
}
