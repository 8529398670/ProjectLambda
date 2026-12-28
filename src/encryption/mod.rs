//! The only module that uses crypto crates. Everything the host seals, hashes or
//! draws at random goes through it, so there is one place to read when checking
//! how that is done.

mod boxes;
mod codes;
mod files;
mod handshake;
mod hashes;
mod hooks;
mod passkeys;
mod push;
mod sealing;
mod signing;
mod subkeys;
mod uuid;

#[ cfg( test ) ]
mod tests;

#[ cfg( test ) ]
pub( crate ) use boxes::seal_subkey;
pub use boxes::{
	BOX_GROWS , BOX_PUBLIC_SIZE , BoxKey , BoxPublicKey , CARRIER_SIZE , NotPublicKey , SubkeyOf ,
	open_escrow , open_subkey , seal_doc_key_for_account , seal_escrow , seal_job_result ,
};
pub use codes::{ CodeSecret , PasswordHash , new_emergency_code };
pub use files::{
	FileOpener , FileSealer , PART_GROWS , PART_SIZE , PHRASE_START_SIZE , START_SIZE , SealedKind ,
	SentSum , Sum , sealed_size ,
};
pub use handshake::ConnectionKeys;
pub use hashes::{
	SecretHash , code_hash , csrf_token , file_tag , good_csrf_token , hash_doc_id , hash_piece ,
	hash_request , hash_text , hmac_sha256 , is_equal , list_id_for , made_doc_id , page_file_secret ,
	read_page_file_secret , script_hash , sha256 , short_hash ,
};
pub use hooks::HookCheck;
#[ cfg( test ) ]
pub( crate ) use passkeys::tests::TestPasskey;
pub use passkeys::{ BadPasskey , PasskeyKey , Said };
pub use push::{ BadPushKeys , PUSH_SIZE , PushKey , PushTo };
pub use sealing::{
	BODY_GROWS , CannotOpen , WRAPPED_KEY_SIZE , Way , WrappedFor , count_files_keys , open_beside ,
	open_body , open_box_secret , open_file_info , open_message , open_note , open_piece , open_record ,
	seal_beside , seal_body , seal_event , seal_file_info , seal_message , seal_note , seal_piece ,
	seal_record , unwrap_doc_key , unwrap_file_key , unwrap_files_keys , unwrap_for_collection ,
	wrap_doc_key , wrap_file_key , wrap_files_keys , wrap_for_collection ,
};
pub use signing::{
	BadSignature , DocChange , DocNote , SIGNATURE_SIZE , SignKey , SignPublicKey , SignedMode ,
	Statement , UnderList ,
};
pub use subkeys::{
	ApiSecret , CollectionKey , CsrfKey , DocIdKey , DocKey , FileKey , FilesKey , HostKeys ,
	InstanceKeys , Key , MessageKey , PageFileKey , RecordKey , RequestKey , WrapKey ,
};
pub use uuid::{ NotUuid , Uuid };

/// The size of every key, in bytes.
pub const KEY_SIZE: usize = 32;

/// Draws bytes from the system.
///
/// # Panics
///
/// If the system has no randomness to give. Nothing may go on without it.
#[ must_use ]
pub fn random<const SIZE: usize>() -> [ u8; SIZE ] {
	let mut bytes = [ 0; SIZE ];
	getrandom::fill( &mut bytes ).expect( "the system gives randomness" );
	bytes
}
