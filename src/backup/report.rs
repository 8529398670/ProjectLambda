//! What the restore test says about a backup. Only the machine with the saved keys can sign it.

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use crate::encryption::{ SignKey , SignPublicKey , Statement , Uuid };

/// The most that it can say about what is wrong, in bytes.
const LONGEST_PROBLEM: usize = 2000;
/// The largest that a report can be.
pub const LARGEST: usize = 8 * 1024;
/// How far the clock of the other machine can be ahead.
const AHEAD: SignedDuration = SignedDuration::from_mins( 10 );

/// One run of the restore test.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Report {
	/// The newest backup, unless none could even be read.
	pub backup: Option<Uuid> ,
	/// When the test ended.
	pub at: Timestamp ,
	pub seconds: u64 ,
	/// What is wrong, or nothing if the backup is good.
	pub problem: Option<String> ,
}

#[ derive( Serialize , Deserialize ) ]
struct Signed {
	report: String ,
	/// In Base64url.
	signature: String ,
}

impl Report {
	#[ must_use ]
	pub fn new( backup: Option<Uuid> , seconds: u64 , problem: Option<String> ) -> Self {
		let cut = |mut text: String| {
			text.truncate( text.floor_char_boundary( LONGEST_PROBLEM ) );
			text
		};
		Self { backup , at: Timestamp::now() , seconds , problem: problem.map( cut ) }
	}

	/// The text to send to the host.
	///
	/// # Errors
	///
	/// None that can happen.
	pub fn sign( &self , key: &SignKey ) -> Result<String> {
		let report = serde_json::to_string( self )?;
		let signature = URL_SAFE_NO_PAD.encode( key.sign( &Statement::backup_tested( &report ) ) );
		Ok( serde_json::to_string( &Signed { report , signature } )? )
	}

	/// Reads one that has come, if it is signed with one of these keys and from after `last`.
	pub( super ) fn read(
		text: &[ u8 ] ,
		keys: &[ SignPublicKey ] ,
		last: Option<Timestamp> ,
		now: Timestamp ,
	) -> Result<Self> {
		let signed: Signed = serde_json::from_slice( text )?;
		let signature = URL_SAFE_NO_PAD.decode( &signed.signature )?;
		let statement = Statement::backup_tested( &signed.report );
		let is_right = keys.iter().any( |key| key.check( &statement , &signature ).is_ok() );
		anyhow::ensure!( is_right , "another key signed it" );
		let report: Self = serde_json::from_str( &signed.report ).context( "the report" )?;
		anyhow::ensure!( last.is_none_or( |last| report.at > last ) , "it is an old one" );
		anyhow::ensure!( report.at <= now + AHEAD , "it is from the future" );
		Ok( report )
	}
}
