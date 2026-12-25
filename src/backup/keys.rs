//! The keys that only the owner keeps. `host save-keys` makes them and prints them. The host gets
//! the public halves, so it can make backups and not open them.

use anyhow::{ Context as _ , Result , bail };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };
use zeroize::Zeroizing;

use crate::encryption::{ BoxKey , BoxPublicKey , Key , SignKey , SignPublicKey , Uuid , hash_text };
use crate::store::{ BACKUP_KEYS , Tx , WriteTx };

/// Those that are in use, those that wait for their code, and whether the setup waits for it.
const NOW: &[ u8 ] = b"now";
const NEXT: &[ u8 ] = b"next";
const ASKED: &[ u8 ] = b"asked";

/// How many characters the code has.
const CODE: usize = 8;
/// None of them looks like another.
const SIGNS: &[ u8; 32 ] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// What the owner saves. Nothing of it is ever written down here.
#[ derive( Clone , Debug ) ]
pub struct Saved {
	/// What `secret.key` has.
	pub secret: Key ,
	/// Opens backups.
	pub backup: Key ,
	/// Signs what the restore test found.
	pub report: Key ,
}

impl Saved {
	/// New keys beside the host's own one.
	#[ must_use ]
	pub fn new( secret: Key ) -> Self {
		Self { secret , backup: Key::random() , report: Key::random() }
	}

	#[ must_use ]
	pub fn opener( &self ) -> BoxKey {
		BoxKey::saved( &self.backup )
	}

	/// The host's half of them.
	#[ must_use ]
	pub fn public( &self ) -> Public {
		let ( backup , report ) = ( self.opener().public() , SignKey::saved( &self.report ).public() );
		Public {
			backup: URL_SAFE_NO_PAD.encode( backup.as_bytes() ) ,
			report: URL_SAFE_NO_PAD.encode( report.as_bytes() ) ,
			code: self.code() ,
		}
	}

	fn lines( &self ) -> Zeroizing<String> {
		let [ secret , backup , report ] =
			[ &self.secret , &self.backup , &self.report ].map( |key| Zeroizing::new( key.to_hex() ) );
		Zeroizing::new( format!( "secret: {}\nbackup: {}\nreport: {}\n" , *secret , *backup , *report ) )
	}

	/// It follows from the keys, so it also shows that they were saved without a mistake.
	#[ must_use ]
	pub fn code( &self ) -> String {
		let hash = hash_text( &self.lines() );
		hash.bytes()
			.take( CODE )
			.map( |byte| char::from( SIGNS[ usize::from( byte ) % SIGNS.len() ] ) )
			.collect()
	}

	/// The whole text for the owner. Its last line is the code.
	#[ must_use ]
	pub fn to_text( &self , address: &str , day: &str ) -> Zeroizing<String> {
		Zeroizing::new( format!(
			"# The keys of the host at {address}, made on {day}.\n\
			# With them and a backup, everything can be put back on a new machine. Keep them where only\n\
			# the owner can get to them, and not on the machine of the host.\n\
			{}code: {}\n" ,
			*self.lines() ,
			self.code()
		) )
	}

	/// Reads such a text again.
	///
	/// # Errors
	///
	/// If something is missing or was changed.
	pub fn read( text: &str ) -> Result<Self> {
		let find = |name: &str| {
			let mut lines = text.lines().filter_map( |line| line.trim().split_once( ':' ) );
			let found = lines.find( |( own , _ )| *own == name ).map( |( _ , value )| value.trim() );
			found.with_context( || format!( "the saved keys have no {name}" ) )
		};
		let key = |name: &str| {
			Key::from_hex( find( name )? ).with_context( || format!( "the saved {name} is not a key" ) )
		};
		let saved =
			Self { secret: key( "secret" )? , backup: key( "backup" )? , report: key( "report" )? };
		if clean( find( "code" )? ) != saved.code() {
			bail!( "the saved keys do not belong to their code, so one of them was changed" );
		}
		Ok( saved )
	}
}

/// What the host gets.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Public {
	backup: String ,
	report: String ,
	code: String ,
}

impl Public {
	/// Reads what a command sent.
	///
	/// # Errors
	///
	/// If these are no keys.
	pub fn read( backup: String , report: String , code: String ) -> Result<Self> {
		let made = Self { backup , report , code };
		made.seal_to()?;
		made.checker()?;
		Ok( made )
	}

	#[ must_use ]
	pub fn parts( &self ) -> [ &str; 3 ] {
		[ &self.backup , &self.report , &self.code ]
	}

	/// What backups are sealed to.
	///
	/// # Errors
	///
	/// If it is not a key.
	pub fn seal_to( &self ) -> Result<BoxPublicKey> {
		Ok( BoxPublicKey::read( &URL_SAFE_NO_PAD.decode( &self.backup )? )? )
	}

	/// What the reports of the restore test are checked with.
	///
	/// # Errors
	///
	/// If it is not a key.
	pub fn checker( &self ) -> Result<SignPublicKey> {
		Ok( SignPublicKey::read( &URL_SAFE_NO_PAD.decode( &self.report )? )? )
	}
}

/// Keys that the host knows, with when they were made or confirmed.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Known {
	pub id: Uuid ,
	pub at: Timestamp ,
	pub public: Public ,
}

/// Keeps new keys until the owner has typed their code.
pub fn offer( tx: &WriteTx , public: Public ) -> Result<()> {
	tx.put( BACKUP_KEYS , NEXT , &Known { id: Uuid::random() , at: Timestamp::now() , public } )
}

/// Those that wait for their code.
pub fn offered( tx: &Tx ) -> Result<Option<Known>> {
	tx.get( BACKUP_KEYS , NEXT )
}

/// Those in use.
pub fn current( tx: &Tx ) -> Result<Option<Known>> {
	tx.get( BACKUP_KEYS , NOW )
}

/// Every key that a backup can still be sealed to, by its ID.
pub fn known( tx: &Tx ) -> Result<Vec<Known>> {
	let places = tx.list::<serde_json::Value>( BACKUP_KEYS , b"old" , None , usize::MAX )?;
	places.into_iter().map( |( _ , value )| Ok( serde_json::from_value( value )? ) ).collect()
}

fn old_place( id: Uuid ) -> Vec<u8> {
	[ b"old" , id.as_bytes() ].concat()
}

/// Takes the new keys into use if this is their code. The ones before stay known until `forget`.
pub fn confirm( tx: &WriteTx , code: &str ) -> Result<bool> {
	let Some( next ) = offered( tx )?.filter( |next| clean( code ) == next.public.code ) else {
		return Ok( false );
	};
	if let Some( old ) = current( tx )? {
		tx.put( BACKUP_KEYS , &old_place( old.id ) , &old )?;
	}
	tx.put( BACKUP_KEYS , NOW , &Known { at: Timestamp::now() , ..next } )?;
	tx.delete( BACKUP_KEYS , NEXT )?;
	tx.delete( BACKUP_KEYS , ASKED )?;
	Ok( true )
}

/// Forgets keys that no backup is sealed to any more.
pub fn forget( tx: &WriteTx , id: Uuid ) -> Result<()> {
	tx.delete( BACKUP_KEYS , &old_place( id ) )
}

/// Stops using the keys that the host has. Older backups are still sealed to them, and there is
/// no new one until the owner has saved others.
pub fn end( tx: &WriteTx ) -> Result<()> {
	if let Some( old ) = current( tx )? {
		tx.put( BACKUP_KEYS , &old_place( old.id ) , &old )?;
	}
	tx.delete( BACKUP_KEYS , NOW )?;
	tx.delete( BACKUP_KEYS , NEXT )
}

/// Has the setup of a new host wait for the code.
pub fn ask( tx: &WriteTx ) -> Result<()> {
	tx.put( BACKUP_KEYS , ASKED , &true )
}

pub fn is_asked( tx: &Tx ) -> Result<bool> {
	Ok( tx.get::<bool>( BACKUP_KEYS , ASKED )?.is_some() )
}

/// A code as it is printed, whatever someone typed around it.
fn clean( code: &str ) -> String {
	code.chars()
		.filter( char::is_ascii_alphanumeric )
		.map( |sign| sign.to_ascii_uppercase() )
		.collect()
}
