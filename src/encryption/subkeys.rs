use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use blake2::Blake2bMac;
use blake2::digest::consts::U32;
use blake2::digest::{ KeyInit , Mac };
use zeroize::{ Zeroize , ZeroizeOnDrop };

use super::boxes::BoxKey;
use super::push::PushKey;
use super::signing::SignKey;
use super::{ KEY_SIZE , Uuid , random };

/// Any secret key. It is wiped from memory when it is dropped.
#[ derive( Clone , PartialEq , Eq , Zeroize , ZeroizeOnDrop ) ]
pub struct Key( pub( super ) [ u8; KEY_SIZE ] );

/// No key ever shows itself in a log, whatever holds it.
impl fmt::Debug for Key {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[key]" )
	}
}

impl Key {
	#[ must_use ]
	pub fn random() -> Self {
		Self( random() )
	}

	/// Reads the 64 hex characters of `secret.key`.
	#[ must_use ]
	pub fn from_hex( text: &str ) -> Option<Self> {
		let digits = text.as_bytes();
		if digits.len() != 2 * KEY_SIZE {
			return None;
		}
		let mut key = Self( [ 0; KEY_SIZE ] );
		for ( byte , pair ) in key.0.iter_mut().zip( digits.as_chunks::<2>().0 ) {
			let high = char::from( pair[ 0 ] ).to_digit( 16 )?;
			let low = char::from( pair[ 1 ] ).to_digit( 16 )?;
			*byte = u8::try_from( high << 4 | low ).ok()?;
		}
		Some( key )
	}

	/// The 64 hex characters for `secret.key`, and for nothing else.
	#[ must_use ]
	pub fn to_hex( &self ) -> String {
		self.0.iter().map( |byte| format!( "{byte:02x}" ) ).collect()
	}
}

// Each kind of key has a type of its own, so one cannot be handed to a function
// that wants another.

/// Seals the records of one database.
#[ derive( Clone , Debug ) ]
pub struct RecordKey( pub( super ) Key );

/// Hides the IDs of docs in an instance's index.
#[ derive( Clone , Debug ) ]
pub struct DocIdKey( pub( super ) Key );

/// Wraps the keys of an instance's docs.
#[ derive( Clone , Debug ) ]
pub struct WrapKey( pub( super ) Key );

/// Hides requests and their retry keys, which can say something about docs.
#[ derive( Clone , Debug ) ]
pub struct RequestKey( pub( super ) Key );

/// Signs the addresses of page files.
#[ derive( Clone , Debug ) ]
pub struct PageFileKey( pub( super ) Key );

/// Makes CSRF tokens.
#[ derive( Clone , Debug ) ]
pub struct CsrfKey( pub( super ) Key );

/// Seals the body of one doc.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct DocKey( pub( super ) Key );

impl DocKey {
	#[ must_use ]
	pub fn random() -> Self {
		Self( Key::random() )
	}

	/// Shows one of a doc that the host can read to a device that is about to seal the doc.
	#[ must_use ]
	pub fn show( &self ) -> String {
		URL_SAFE_NO_PAD.encode( self.0.0 )
	}

	/// Takes one that a device opened. The bytes are wiped.
	#[ must_use ]
	pub fn read( mut raw: Vec<u8> ) -> Option<Self> {
		let key = raw.as_slice().try_into().ok().map( |raw| Self( Key( raw ) ) );
		raw.zeroize();
		key
	}
}

/// Wraps the keys of the files that are attached to a doc while it has one key.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct FilesKey( pub( super ) Key );

impl FilesKey {
	/// It follows from the doc's own key, so files that are attached after a device gave the doc a
	/// new one do not open with anything from before.
	#[ must_use ]
	pub fn of( key: &DocKey ) -> Self {
		Self( subkey( &key.0 , "doc.files-key" , None ) )
	}
}

/// Wraps the keys of the docs of one collection, as browsers do it for an account or a list.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct CollectionKey( pub( super ) Key );

impl CollectionKey {
	/// Takes one that a device gave. The bytes are wiped.
	#[ must_use ]
	pub fn read( raw: Vec<u8> ) -> Option<Self> {
		DocKey::read( raw ).map( |key| Self( key.0 ) )
	}

	/// The key itself, in Base64url, for a device of whoever it is from.
	#[ must_use ]
	pub fn reveal( &self ) -> String {
		URL_SAFE_NO_PAD.encode( self.0.0 )
	}
}

/// Seals one file.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct FileKey( pub( super ) Key );

impl FileKey {
	#[ must_use ]
	pub fn random() -> Self {
		Self( Key::random() )
	}

	/// Takes one that a device made. The bytes are wiped.
	#[ must_use ]
	pub fn read( raw: Vec<u8> ) -> Option<Self> {
		DocKey::read( raw ).map( |key| Self( key.0 ) )
	}

	/// The key itself, in Base64url, for a device that may open the file.
	#[ must_use ]
	pub fn reveal( &self ) -> String {
		URL_SAFE_NO_PAD.encode( self.0.0 )
	}

	/// The key of the copy that a mirror makes of the file. So the two have nothing in common that
	/// anybody sees.
	#[ must_use ]
	pub fn for_mirror( &self , mirror: Uuid ) -> Self {
		Self( subkey( &self.0 , "file.copy" , Some( mirror ) ) )
	}

	/// The UUID of the file, which follows from its key. So nobody can pass off a file of
	/// another key as this one.
	#[ must_use ]
	pub fn id( &self ) -> Uuid {
		let whole = subkey( &self.0 , "file.id" , None );
		Uuid( std::array::from_fn( |at| whole.0[ at ] ) )
	}
}

/// The secret of an API key, as long as a request with it runs.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct ApiSecret( Key );

impl ApiSecret {
	#[ must_use ]
	pub fn new( secret: [ u8; KEY_SIZE ] ) -> Self {
		Self( Key( secret ) )
	}

	/// What browsers seal the keys of collections to.
	#[ must_use ]
	pub fn box_key( &self ) -> BoxKey {
		BoxKey::from_seed( &subkey( &self.0 , "key.box" , None ) )
	}

	/// What its changes to end-to-end docs are signed with.
	#[ must_use ]
	pub fn sign_key( &self ) -> SignKey {
		SignKey::from_seed( &subkey( &self.0 , "key.sign" , None ) )
	}
}

/// Seals the messages of one connection that go one way.
#[ derive( Clone , Debug ) ]
pub struct MessageKey( pub( super ) Key );

/// The keys made from `secret.key`. Nothing is sealed with that one itself.
#[ derive( Clone , Debug ) ]
pub struct HostKeys {
	pub records: RecordKey ,
	/// For the records of the logs.
	pub logs: RecordKey ,
	pub page_files: PageFileKey ,
	pub csrf: CsrfKey ,
	/// What the browser opens a connection to.
	pub connections: BoxKey ,
	secret: Key ,
}

/// The keys of one instance. They open nothing of another.
#[ derive( Clone , Debug ) ]
pub struct InstanceKeys {
	pub records: RecordKey ,
	pub doc_ids: DocIdKey ,
	pub doc_keys: WrapKey ,
	pub requests: RequestKey ,
	root: Key ,
}

impl HostKeys {
	#[ must_use ]
	pub fn new( secret: Key ) -> Self {
		Self {
			records: RecordKey( subkey( &secret , "host.records" , None ) ) ,
			logs: RecordKey( subkey( &secret , "host.logs" , None ) ) ,
			page_files: PageFileKey( subkey( &secret , "host.page-files" , None ) ) ,
			csrf: CsrfKey( subkey( &secret , "host.csrf" , None ) ) ,
			connections: BoxKey::from_seed( &subkey( &secret , "host.box" , None ) ) ,
			secret ,
		}
	}

	/// What the copies are sealed to that stay on this machine.
	#[ must_use ]
	pub fn local_copies( &self ) -> BoxKey {
		BoxKey::from_seed( &subkey( &self.secret , "host.local" , None ) )
	}

	/// What the host signs with when it sends to a push service. Browsers tie what they give out to
	/// its public half.
	#[ must_use ]
	pub fn push( &self ) -> PushKey {
		PushKey::from_seed( &subkey( &self.secret , "host.push" , None ) )
	}

	#[ must_use ]
	pub fn instance( &self , id: Uuid ) -> InstanceKeys {
		let root = instance_root( &self.secret , id );
		InstanceKeys {
			records: RecordKey( subkey( &root , "records" , None ) ) ,
			doc_ids: DocIdKey( subkey( &root , "doc-ids" , None ) ) ,
			doc_keys: WrapKey( subkey( &root , "doc-keys" , None ) ) ,
			requests: RequestKey( subkey( &root , "requests" , None ) ) ,
			root ,
		}
	}
}

impl InstanceKeys {
	/// What a lambda signs its changes to end-to-end docs with. The host signs for
	/// it, and the lambda never sees the key.
	#[ must_use ]
	pub fn lambda( &self , id: Uuid ) -> SignKey {
		SignKey::from_seed( &subkey( &self.root , "lambda.sign" , Some( id ) ) )
	}

	/// What browsers seal the keys of collections to, where the owner picked that the host can
	/// open everything.
	#[ must_use ]
	pub fn escrow( &self ) -> BoxKey {
		BoxKey::from_seed( &subkey( &self.root , "escrow.box" , None ) )
	}
}

pub( super ) fn instance_root( secret: &Key , id: Uuid ) -> Key {
	subkey( secret , "instance" , Some( id ) )
}

/// BLAKE2b keyed with the parent over a label, and over 0x00 and a UUID when the
/// key belongs to one thing.
pub( super ) fn subkey( parent: &Key , label: &str , owner: Option<Uuid> ) -> Key {
	match owner {
		None => Key( keyed_hash( parent , &[ label.as_bytes() ] ) ) ,
		Some( id ) => Key( keyed_hash( parent , &[ label.as_bytes() , &[ 0 ] , id.as_bytes() ] ) ) ,
	}
}

/// Keyed BLAKE2b over the parts, one after the other.
pub( super ) fn keyed_hash( key: &Key , parts: &[ &[ u8 ] ] ) -> [ u8; 32 ] {
	let mut hash =
		<Blake2bMac<U32> as KeyInit>::new_from_slice( &key.0 ).expect( "BLAKE2b takes 32 bytes" );
	for part in parts {
		Mac::update( &mut hash , part );
	}
	hash.finalize().into_bytes().into()
}
