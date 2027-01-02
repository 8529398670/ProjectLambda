use std::fmt;

use ed25519_dalek::{ Signature , Signer as _ , SigningKey , VerifyingKey };

use super::boxes::{ BoxPublicKey , NotPublicKey };
use super::hashes::{ fingerprint , hash };
use super::subkeys::Key;
use super::{ KEY_SIZE , Uuid };

// Every signature starts with one byte that names its algorithm, from the same list
// as sealed values.
const ED25519: u8 = 0x81;

/// The size of a signature with its first byte.
pub const SIGNATURE_SIZE: usize = 65;

/// Signs. It is wiped from memory when it is dropped.
#[ derive( Clone ) ]
pub struct SignKey( SigningKey );

/// Checks what the private half signed.
#[ derive( Clone , PartialEq , Eq ) ]
pub struct SignPublicKey( VerifyingKey );

/// The one answer for a signature that does not hold, whatever is wrong with it.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct BadSignature;

impl fmt::Display for BadSignature {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "the signature does not hold" )
	}
}

impl std::error::Error for BadSignature {}

impl fmt::Debug for SignKey {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[key]" )
	}
}

impl fmt::Debug for SignPublicKey {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( &self.fingerprint() )
	}
}

/// Exactly what a signature is over. The label says what kind of thing it is, so a
/// signature of one kind never holds for another.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Statement {
	label: &'static str ,
	fields: Vec<u8> ,
}

/// Who can read a collection, as its owner's device signs it.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum SignedMode {
	HostReadable = 1 ,
	EndToEnd = 2 ,
}

/// The new state of a doc.
#[ derive( Clone , Copy , Debug ) ]
pub struct DocChange<'a> {
	pub instance: Uuid ,
	pub collection: Uuid ,
	pub doc: Uuid ,
	pub account: Uuid ,
	pub revision: u64 ,
	pub deleted: bool ,
	pub action: Uuid ,
	pub key_number: u64 ,
	/// The wrapped key and the body, both sealed.
	pub key: &'a [ u8 ] ,
	pub body: &'a [ u8 ] ,
	/// The wrapped keys of its older files, or nothing.
	pub files_keys: &'a [ u8 ] ,
	pub id: &'a str ,
}

/// The list that a shared doc is saved under: which version of it gave the right, and which of its
/// secrets the doc's key is sealed with.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct UnderList {
	pub list: Uuid ,
	pub number: u64 ,
	pub secret: u64 ,
}

/// The note about one change of a doc, which says how it is taken back.
#[ derive( Clone , Copy , Debug ) ]
pub struct DocNote<'a> {
	pub instance: Uuid ,
	pub collection: Uuid ,
	pub doc: Uuid ,
	pub account: Uuid ,
	pub revision: u64 ,
	pub action: Uuid ,
	pub key_number: u64 ,
	/// As it was sealed.
	pub note: &'a [ u8 ] ,
}

impl DocChange<'_> {
	/// Which doc it is, and who changed it.
	fn place( &self ) -> Vec<u8> {
		let ids = [ self.instance , self.collection , self.doc , self.account ];
		ids.iter().flat_map( |id| id.as_bytes().iter().copied() ).collect()
	}

	/// What it is now.
	fn rest( &self ) -> Vec<u8> {
		[
			&self.revision.to_be_bytes() ,
			[ u8::from( self.deleted ) ].as_slice() ,
			self.action.as_bytes() ,
			&self.key_number.to_be_bytes() ,
			&size( self.key ) ,
			self.key ,
			&size( self.body ) ,
			self.body ,
			&size( self.files_keys ) ,
			self.files_keys ,
			self.id.as_bytes() ,
		]
		.concat()
	}
}

impl DocNote<'_> {
	fn fields( &self ) -> Vec<u8> {
		[
			self.instance.as_bytes() ,
			self.collection.as_bytes() ,
			self.doc.as_bytes() ,
			self.account.as_bytes() ,
			self.revision.to_be_bytes().as_slice() ,
			self.action.as_bytes() ,
			&self.key_number.to_be_bytes() ,
			&hash( self.note ) ,
		]
		.concat()
	}
}

impl Statement {
	/// One version of the list of who holds the owner key, as the exact text.
	#[ must_use ]
	pub fn owner_list( text: &str ) -> Self {
		Self::of( "owner.list" , &[ text.as_bytes() ] )
	}

	/// The same for somebody who is not the owner.
	#[ must_use ]
	pub fn person_list( text: &str ) -> Self {
		Self::of( "person.list" , &[ text.as_bytes() ] )
	}

	/// The key that others seal their secrets to for the owner, as the exact text.
	#[ must_use ]
	pub fn owner_recovery( text: &str ) -> Self {
		Self::of( "owner.recovery" , &[ text.as_bytes() ] )
	}

	/// That the owner made a link which brings a person's secret back, with the hash of what
	/// is sealed in it, and until when it works, in seconds.
	#[ must_use ]
	pub fn person_restore( person: Uuid , link: Uuid , sealed: &[ u8 ] , ends: u64 ) -> Self {
		let parts: [ &[ u8 ]; 4 ] =
			[ person.as_bytes() , link.as_bytes() , &hash( sealed ) , &ends.to_be_bytes() ];
		Self::of( "person.restore" , &parts )
	}

	/// That an account knows whose list started with the text that has this hash.
	#[ must_use ]
	pub fn person_voucher( person: Uuid , first: &[ u8; 32 ] ) -> Self {
		Self::of( "person.voucher" , &[ person.as_bytes() , first ] )
	}

	/// What somebody says about their key to others, as the exact text.
	#[ must_use ]
	pub fn person_public( text: &str ) -> Self {
		Self::of( "person.public" , &[ text.as_bytes() ] )
	}

	/// That an account knows somebody whose first such text has this hash.
	#[ must_use ]
	pub fn person_known( person: Uuid , first: &[ u8; 32 ] ) -> Self {
		Self::of( "person.known" , &[ person.as_bytes() , first ] )
	}

	/// The public keys of an account, as the exact text.
	#[ must_use ]
	pub fn account_public( text: &str ) -> Self {
		Self::of( "account.public" , &[ text.as_bytes() ] )
	}

	/// What a lambda may change in one call, as the exact text.
	#[ must_use ]
	pub fn lambda_permit( text: &str ) -> Self {
		Self::of( "lambda.permit" , &[ text.as_bytes() ] )
	}

	/// What one API key of an account may do with end-to-end docs, as the exact text.
	#[ must_use ]
	pub fn account_right( text: &str ) -> Self {
		Self::of( "account.right" , &[ text.as_bytes() ] )
	}

	/// Which rights of an account count, as the exact text.
	#[ must_use ]
	pub fn account_rights( text: &str ) -> Self {
		Self::of( "account.rights" , &[ text.as_bytes() ] )
	}

	/// Where an account, a person, a list, a collection or an instance went, as the exact text.
	#[ must_use ]
	pub fn merged_into( text: &str ) -> Self {
		Self::of( "merged.into" , &[ text.as_bytes() ] )
	}

	/// That an account goes along with a merge, with the hash of its keys as they were sealed for it.
	#[ must_use ]
	pub fn merge_yes( merge: Uuid , keys: &[ u8; 32 ] ) -> Self {
		Self::of( "merge.yes" , &[ merge.as_bytes() , keys ] )
	}

	/// One sealed part of a copy that an account offers to another one, by its number.
	#[ must_use ]
	pub fn carry_part( offer: Uuid , number: u64 , to: Uuid , sealed: &[ u8 ] ) -> Self {
		let parts: [ &[ u8 ]; 4 ] =
			[ offer.as_bytes() , &number.to_be_bytes() , to.as_bytes() , &hash( sealed ) ];
		Self::of( "carry.part" , &parts )
	}

	/// That the owner has somebody send a copy to somebody else. `what` is the exact text of the offer.
	#[ must_use ]
	pub fn copy_offer( offer: Uuid , from: Uuid , to: Uuid , what: &str ) -> Self {
		let parts: [ &[ u8 ]; 4 ] =
			[ offer.as_bytes() , from.as_bytes() , to.as_bytes() , what.as_bytes() ];
		Self::of( "copy.offer" , &parts )
	}

	/// That an account says yes to a mirror. `text` is the exact text of the agreement.
	#[ must_use ]
	pub fn mirror_agree( mirror: Uuid , from: Uuid , to: Uuid , text: &str ) -> Self {
		let parts: [ &[ u8 ]; 4 ] =
			[ mirror.as_bytes() , from.as_bytes() , to.as_bytes() , text.as_bytes() ];
		Self::of( "mirror.agree" , &parts )
	}

	/// What a side of a mirror said of a doc of the other account, as the exact text or as it is sealed.
	/// The doc is the one that the mirror has it from.
	#[ must_use ]
	pub fn mirror_change( mirror: Uuid , doc: Uuid , number: u64 , to: Uuid , said: &[ u8 ] ) -> Self {
		let parts: [ &[ u8 ]; 5 ] = [
			mirror.as_bytes() ,
			doc.as_bytes() ,
			&number.to_be_bytes() ,
			to.as_bytes() ,
			&hash( said ) ,
		];
		Self::of( "mirror.change" , &parts )
	}

	/// What the restore test says about a backup, as the exact text.
	#[ must_use ]
	pub fn backup_tested( text: &str ) -> Self {
		Self::of( "backup.tested" , &[ text.as_bytes() ] )
	}

	#[ must_use ]
	pub fn doc_change( change: &DocChange<'_> ) -> Self {
		Self::of( "doc.change" , &[ &change.place() , &change.rest() ] )
	}

	/// The new state of a doc that is under a list.
	#[ must_use ]
	pub fn doc_shared( change: &DocChange<'_> , under: UnderList ) -> Self {
		let parts: [ &[ u8 ]; 5 ] = [
			&change.place() ,
			under.list.as_bytes() ,
			&under.number.to_be_bytes() ,
			&under.secret.to_be_bytes() ,
			&change.rest() ,
		];
		Self::of( "doc.shared" , &parts )
	}

	#[ must_use ]
	pub fn doc_undo( note: &DocNote<'_> ) -> Self {
		Self::of( "doc.undo" , &[ &note.fields() ] )
	}

	/// The same for a doc that is under a list, in the version with this number.
	#[ must_use ]
	pub fn doc_shared_undo( note: &DocNote<'_> , list: Uuid , number: u64 ) -> Self {
		let parts: [ &[ u8 ]; 3 ] = [ &note.fields() , list.as_bytes() , &number.to_be_bytes() ];
		Self::of( "doc.shared-undo" , &parts )
	}

	/// One version of who is on a list, as the exact text.
	#[ must_use ]
	pub fn list_text( text: &str ) -> Self {
		Self::of( "list.text" , &[ text.as_bytes() ] )
	}

	/// One version of the overall pick, as the exact text.
	#[ must_use ]
	pub fn pick( text: &str ) -> Self {
		Self::of( "encryption.pick" , &[ text.as_bytes() ] )
	}

	/// What a link for people with no account gives, as the exact text.
	#[ must_use ]
	pub fn link_text( text: &str ) -> Self {
		Self::of( "link.text" , &[ text.as_bytes() ] )
	}

	#[ must_use ]
	pub fn collection_mode(
		instance: Uuid ,
		collection: Uuid ,
		number: u64 ,
		mode: SignedMode ,
	) -> Self {
		let parts =
			[ instance.as_bytes() , collection.as_bytes() , &number.to_be_bytes() , &[ mode as u8 ] ];
		Self::of( "collection.mode" , &parts )
	}

	/// That a device opened the connection with this handshake.
	#[ must_use ]
	pub fn connection_open( handshake: &[ u8; 32 ] ) -> Self {
		Self::of( "connection.open" , &[ handshake ] )
	}

	/// That a passkey or recovery key signs in a device with these keys, on the
	/// connection with this handshake.
	#[ must_use ]
	pub fn holder_sign_in(
		handshake: &[ u8; 32 ] ,
		device_box: &BoxPublicKey ,
		device_sign: &SignPublicKey ,
	) -> Self {
		Self::of( "holder.sign-in" , &[ handshake , device_box.as_bytes() , device_sign.as_bytes() ] )
	}

	fn of( label: &'static str , parts: &[ &[ u8 ] ] ) -> Self {
		Self { label , fields: parts.concat() }
	}

	fn bytes( &self ) -> Vec<u8> {
		signed_bytes( self.label , &self.fields )
	}
}

impl SignKey {
	/// Every pair follows from 32 secret bytes.
	pub( super ) fn from_seed( seed: &Key ) -> Self {
		Self( SigningKey::from_bytes( &seed.0 ) )
	}

	/// The one that follows from a key which only the owner has.
	#[ must_use ]
	pub fn saved( key: &Key ) -> Self {
		Self::from_seed( key )
	}

	/// The key of a device in a test. Real ones are made in browsers.
	#[ cfg( test ) ]
	pub fn random() -> Self {
		Self::from_seed( &Key::random() )
	}

	#[ must_use ]
	pub fn public( &self ) -> SignPublicKey {
		SignPublicKey( self.0.verifying_key() )
	}

	#[ must_use ]
	pub fn sign( &self , statement: &Statement ) -> [ u8; SIGNATURE_SIZE ] {
		self.sign_bytes( &statement.bytes() )
	}

	pub( super ) fn sign_bytes( &self , bytes: &[ u8 ] ) -> [ u8; SIGNATURE_SIZE ] {
		let mut signature = [ ED25519; SIGNATURE_SIZE ];
		signature[ 1.. ].copy_from_slice( &self.0.sign( bytes ).to_bytes() );
		signature
	}
}

impl SignPublicKey {
	/// # Errors
	///
	/// If the size is wrong, or it is a key for which anyone can make signatures.
	pub fn read( raw: &[ u8 ] ) -> Result<Self , NotPublicKey> {
		let raw = <&[ u8; KEY_SIZE ]>::try_from( raw ).map_err( |_| NotPublicKey )?;
		let key = VerifyingKey::from_bytes( raw ).map_err( |_| NotPublicKey )?;
		if key.is_weak() { Err( NotPublicKey ) } else { Ok( Self( key ) ) }
	}

	#[ must_use ]
	pub fn as_bytes( &self ) -> &[ u8 ] {
		self.0.as_bytes()
	}

	#[ must_use ]
	pub fn fingerprint( &self ) -> String {
		fingerprint( self.0.as_bytes() )
	}

	/// # Errors
	///
	/// If the private half did not sign exactly this.
	pub fn check( &self , statement: &Statement , signature: &[ u8 ] ) -> Result<() , BadSignature> {
		self.check_bytes( &statement.bytes() , signature )
	}

	pub( super ) fn check_bytes( &self , bytes: &[ u8 ] , signature: &[ u8 ] ) -> Result<() , BadSignature> {
		let [ ED25519 , signature @ .. ] = signature else { return Err( BadSignature ) };
		let signature = Signature::from_slice( signature ).map_err( |_| BadSignature )?;
		self.0.verify_strict( bytes , &signature ).map_err( |_| BadSignature )
	}
}

pub( super ) fn signed_bytes( label: &str , fields: &[ u8 ] ) -> Vec<u8> {
	[ label.as_bytes() , &[ 0 , ED25519 ] , fields ].concat()
}

fn size( bytes: &[ u8 ] ) -> [ u8; 8 ] {
	( bytes.len() as u64 ).to_be_bytes()
}
