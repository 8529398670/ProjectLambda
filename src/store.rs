//! The host's databases. Every value in them is sealed for its own place, so a
//! copied file shows only bucket names and UUIDs.

use std::cell::Cell;
use std::fs::{ self , DirBuilder , OpenOptions };
use std::io;
use std::ops::{ Bound , Deref };
use std::os::unix::fs::{ DirBuilderExt as _ , OpenOptionsExt as _ };
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError , RwLock , TryLockError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , anyhow , ensure };
use redb::{
	CommitError , DatabaseError , ReadTransaction , ReadableDatabase as _ , ReadableTable ,
	StorageError , Table , TableDefinition , TableError , TransactionError , WriteTransaction ,
};
use serde::Serialize;
use serde::de::{ DeserializeOwned , IgnoredAny };
use tokio::sync::watch;

use crate::disk::sync_folder;
use crate::encryption::{ HostKeys , InstanceKeys , RecordKey , Uuid , open_record , seal_record };
use crate::log;
use crate::room::{ Asker , Turn , Turns };

/// One group of records in a database.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Bucket( &'static str );

// The buckets of host.db.
pub const PEOPLE: Bucket = Bucket( "people" );
pub const ACCOUNTS: Bucket = Bucket( "accounts" );
pub const INSTANCES: Bucket = Bucket( "instances" );
pub const SESSIONS: Bucket = Bucket( "sessions" );
pub const LINKS: Bucket = Bucket( "links" );
pub const APPS: Bucket = Bucket( "apps" );
pub const PIECES: Bucket = Bucket( "pieces" );
/// The page or lambda that each full name leads to.
pub const ALIASES: Bucket = Bucket( "aliases" );
/// By the page or lambda and the version.
pub const VERSIONS: Bucket = Bucket( "versions" );
pub const REPOS: Bucket = Bucket( "repos" );
/// By the UUID of the release.
pub const RELEASES: Bucket = Bucket( "releases" );
/// By the number of the version.
pub const OWNER_LISTS: Bucket = Bucket( "owner_lists" );
pub const HOLDERS: Bucket = Bucket( "holders" );
/// By the account and the number of its key.
pub const ACCOUNT_KEYS: Bucket = Bucket( "account_keys" );
/// The public halves of these keys and of those in `PERSON_KEYS`, with the signature of whoever
/// has the account, by the same.
pub const ACCOUNT_PUBLIC: Bucket = Bucket( "account_public" );
/// What the three before are for the owner, for everybody else. Each place starts with the person.
pub const PERSON_LISTS: Bucket = Bucket( "person_lists" );
pub const PERSON_HOLDERS: Bucket = Bucket( "person_holders" );
pub const PERSON_KEYS: Bucket = Bucket( "person_keys" );
/// The secret of each person, sealed for the owner.
pub const PERSON_RECOVERY: Bucket = Bucket( "person_recovery" );
/// The public key that these are sealed to, by the number of the owner key.
pub const OWNER_RECOVERY: Bucket = Bucket( "owner_recovery" );
/// Where accounts, people, lists, collections and instances went, by the old UUID and the number of
/// the text.
pub const WENT: Bucket = Bucket( "went" );
/// What is on its way from one place to another: how far it is, and what it still needs.
pub const CARRIES: Bucket = Bucket( "carries" );
/// Merges that can still be taken apart.
pub const MERGES: Bucket = Bucket( "merges" );
/// Two people who become one, until that is final.
pub const UNIONS: Bucket = Bucket( "unions" );
/// Which instances work together, and what each link allows.
pub const INSTANCE_LINKS: Bucket = Bucket( "instance_links" );
/// The copies that somebody offers to somebody else.
pub const OFFERS: Bucket = Bucket( "offers" );
/// Mirrors between two accounts, by their UUID.
pub const MIRRORS: Bucket = Bucket( "mirrors" );
/// The versions of the overall pick, by their numbers.
pub const PICKS: Bucket = Bucket( "picks" );
/// What each person says about their key to others, by the person and the number of the key.
pub const PERSON_PUBLIC: Bucket = Bucket( "person_public" );
/// Who knows somebody by the first of these, by the person and the account that says so.
pub const KNOWN_PEOPLE: Bucket = Bucket( "known_people" );
/// How each person came, and who says that their keys are theirs.
pub const VOUCHERS: Bucket = Bucket( "vouchers" );
pub const INVITES: Bucket = Bucket( "invites" );
/// The accounts that were removed, until nothing of theirs is left.
pub const GONE_ACCOUNTS: Bucket = Bucket( "gone_accounts" );
/// Who can open an app in an instance, by the app and the instance. Without one everybody can.
pub const APP_RIGHTS: Bucket = Bucket( "app_rights" );
/// When each account opened an app last, by the account and the app.
pub const LAST_OPENED: Bucket = Bucket( "last_opened" );
/// What browsers at an app's own address open docs with, sealed, by their session.
pub const APP_KEYS: Bucket = Bucket( "app_keys" );
/// The codes of each person: what their app makes them from, and the hashes of the emergency codes.
pub const SECONDS: Bucket = Bucket( "seconds" );
/// The password of each person and the PIN for their group link, as hashes.
pub const PASSWORDS: Bucket = Bucket( "passwords" );
/// The passkeys that sign in and open no docs, by the person and the hash of the passkey's ID.
pub const PASSKEYS: Bucket = Bucket( "passkeys" );
/// The theme and the shortcuts of each account.
pub const LOOKS: Bucket = Bucket( "looks" );

// The buckets of an instance's database.
pub const COLLECTIONS: Bucket = Bucket( "collections" );
pub const DOC_META: Bucket = Bucket( "doc_meta" );
/// Holds bodies that are sealed with the key of their own doc.
pub const DOC_BODY: Bucket = Bucket( "doc_body" );
pub const DOC_IDS: Bucket = Bucket( "doc_ids" );
/// A few fields of each doc that the host can read, for queries.
pub const DOC_INDEX: Bucket = Bucket( "doc_index" );
/// Earlier states of docs, by the collection, the doc and the revision.
pub const COPIES: Bucket = Bucket( "copies" );
/// Their bodies, sealed as those in `DOC_BODY`.
pub const COPY_BODY: Bucket = Bucket( "copy_body" );
/// What goes once its time is over, by the collection, what it is, and the time.
pub const TO_DELETE: Bucket = Bucket( "to_delete" );
/// Finds docs by when they changed last.
pub const DOC_CHANGES: Bucket = Bucket( "doc_changes" );
/// What is known of each file, besides its pieces.
pub const FILES: Bucket = Bucket( "files" );
/// The files of each doc.
pub const FILES_OF_DOC: Bucket = Bucket( "files_of_doc" );
/// What accounts let lambdas change in their end-to-end docs.
pub const PERMITS: Bucket = Bucket( "permits" );
/// What requests with a retry key gave, for a while.
pub const RETRY_KEYS: Bucket = Bucket( "retry_keys" );
/// The same, by when they were saved.
pub const RETRY_TIMES: Bucket = Bucket( "retry_times" );
/// Which changes that waited in a browser are saved: by the account and their IDs, and by the time.
pub const ONCE: Bucket = Bucket( "once" );
pub const ONCE_TIMES: Bucket = Bucket( "once_times" );
/// Which numbers no lock has had yet.
pub const LOCK_NUMBERS: Bucket = Bucket( "lock_numbers" );
/// What each person did, by the UUID of the action.
pub const ACTIONS: Bucket = Bucket( "actions" );
/// What an action changed, by the action and the number of the part.
pub const ACTION_PARTS: Bucket = Bucket( "action_parts" );
/// How that is taken back, by the same.
pub const ACTION_NOTES: Bucket = Bucket( "action_notes" );
/// The actions of an account in an app, in their order.
pub const ACTIONS_BY: Bucket = Bucket( "actions_by" );
/// Finds the actions that changed a doc or a file.
pub const ACTIONS_OF_DOC: Bucket = Bucket( "actions_of_doc" );
/// What was undone and can be done again, by the account and the app.
pub const ACTION_STACKS: Bucket = Bucket( "action_stacks" );
/// The last numbers of an action and of a part.
pub const ACTION_NUMBERS: Bucket = Bucket( "action_numbers" );

/// What is known of each job, besides its input and its result.
pub const JOBS: Bucket = Bucket( "jobs" );
/// Those two, by the job.
pub const JOB_DATA: Bucket = Bucket( "job_data" );

/// What was deleted for good before its time in the trash was over. A backup from before that
/// must not bring it back.
pub const GONE_EARLY: Bucket = Bucket( "gone_early" );
/// What became of the docs of imports. By the import, the collection there and the doc.
pub const IMPORTED: Bucket = Bucket( "imported" );
/// Move and doc: that the doc has arrived with that move, until the move is over.
pub const CARRIED: Bucket = Bucket( "carried" );
/// The docs of an offer, sealed for whoever it is for, by the offer and the number of the part.
pub const OFFERED: Bucket = Bucket( "offered" );
/// The docs that are in a mirror, by the doc and the mirror.
pub const MIRROR_DOCS: Bucket = Bucket( "mirror_docs" );
/// The docs that a mirror could not go on with yet, by the mirror and the doc.
pub const MIRROR_WAITING: Bucket = Bucket( "mirror_waiting" );
/// What removed accounts owned, by the account.
pub const HANDING_OVER: Bucket = Bucket( "handing_over" );

/// Every version of each list, by the list and its number.
pub const LISTS: Bucket = Bucket( "lists" );
/// What the host knows of each list besides that.
pub const LIST_HEADS: Bucket = Bucket( "list_heads" );
/// The newest secret of a list, sealed for each member, by the list and the member.
pub const LIST_KEYS: Bucket = Bucket( "list_keys" );
/// The secrets before, each sealed with the next one, by the list and the number.
pub const LIST_OLDER: Bucket = Bucket( "list_older" );
/// The keys of collections that browsers sealed for the host, by the account or list and the number
/// of its key.
pub const ESCROW: Bucket = Bucket( "escrow" );
/// API key: what an account signed for it. It stays when the key is stopped, because an old copy can
/// name it.
pub const RIGHTS: Bucket = Bucket( "rights" );
/// Account: the newest text that says which of its rights count.
pub const RIGHTS_LISTS: Bucket = Bucket( "rights_lists" );
/// API key ‖ account or list ‖ number ‖ collection or doc: a key that browsers sealed for it.
pub const KEY_SUBKEYS: Bucket = Bucket( "key_subkeys" );
/// Finds the lists that an account gets to, or that a group is on.
pub const LISTS_OF: Bucket = Bucket( "lists_of" );
/// Account that a link between instances made: what it can have here now.
pub const GUESTS: Bucket = Bucket( "guests" );
/// Account that was merged into another one of the instance: which one stands for it.
pub const STANDS: Bucket = Bucket( "stands" );
/// Group that was merged into another one: which one, and since when.
pub const GROUPS_JOINED: Bucket = Bucket( "groups_joined" );
/// The docs that came from such a group, by the group, the collection and the doc.
pub const GROUP_DOCS: Bucket = Bucket( "group_docs" );
/// Who had a doc in the instance that it came from, by its owner and the doc.
pub const SHARED_BEFORE: Bucket = Bucket( "shared_before" );
/// What `DOC_CHANGES` is for docs under a list, by the list, the collection and the number.
pub const LIST_CHANGES: Bucket = Bucket( "list_changes" );
/// How often somebody came to a list.
pub const LIST_NUMBERS: Bucket = Bucket( "list_numbers" );
/// What accounts can no longer read, by the account, the collection and the number of the change.
pub const LOST: Bucket = Bucket( "lost" );

/// View links and send links. Those that sign somebody in are in `LINKS`.
pub const OPEN_LINKS: Bucket = Bucket( "open_links" );
/// The secrets of its list, sealed for a view link, by the link and the number of the first.
pub const OPEN_LINK_KEYS: Bucket = Bucket( "open_link_keys" );
/// Drop boxes, and what is in them, by the box and the entry.
pub const BOXES: Bucket = Bucket( "boxes" );
pub const BOX_ENTRIES: Bucket = Bucket( "box_entries" );
/// The entries by the box, the time and the ID. A box without a count has none here yet.
pub const BOX_TIMES: Bucket = Bucket( "box_times" );
/// Schedules and triggers, by the account and the ID.
pub const SCHEDULES: Bucket = Bucket( "schedules" );
/// Those that are not paused, by the time of the next run, the account and the ID.
pub const SCHEDULES_DUE: Bucket = Bucket( "schedules_due" );
/// The always-on lambdas that were switched on, and the last note of each, by the lambda.
pub const ALWAYS: Bucket = Bucket( "always" );
pub const ALWAYS_NOTES: Bucket = Bucket( "always_notes" );
/// What outgoing webhooks still have to send, by the time of the next try and an ID.
pub const CALLBACKS: Bucket = Bucket( "callbacks" );
/// The secrets of incoming webhooks, by the ID that is in the address.
pub const HOOKS: Bucket = Bucket( "hooks" );

// The buckets of the logs.
pub const LINES: Bucket = Bucket( "lines" );
/// How much each page and lambda wrote on each day.
pub const LOG_SIZES: Bucket = Bucket( "log_sizes" );

/// When each lambda was called lately, and what that took.
pub const LAMBDA_TIMES: Bucket = Bucket( "lambda_times" );

/// The apps and repos that were removed and can come back.
pub const REMOVED: Bucket = Bucket( "removed" );
/// What the owner changed on the screens of the host, so that it can go back.
pub const SETTING_CHANGES: Bucket = Bucket( "setting_changes" );
/// The same for what admins changed of people, for many at once.
pub const PEOPLE_CHANGES: Bucket = Bucket( "people_changes" );
/// How much an app was used in an instance on a day, by the instance, the app and the day.
pub const USAGE: Bucket = Bucket( "usage" );
/// The day of the last use of a page, lambda or collection, and the day that the counting began.
pub const LAST_USED: Bucket = Bucket( "last_used" );
/// Calls that failed, by the instance, the time and the request.
pub const FAILED_CALLS: Bucket = Bucket( "failed_calls" );
/// Reports of problems, and the picture of each that has one.
pub const REPORTS: Bucket = Bucket( "reports" );
pub const REPORT_PICTURES: Bucket = Bucket( "report_pictures" );
/// Who asked for access to what, by an ID.
pub const ASKS: Bucket = Bucket( "asks" );
/// Announcements, by their ID.
pub const NOTES: Bucket = Bucket( "notes" );
/// Which text of an announcement a person closed, by the person and its ID.
pub const NOTES_CLOSED: Bucket = Bucket( "notes_closed" );
/// The maintenance that the owner planned.
pub const MAINTENANCE: Bucket = Bucket( "maintenance" );
/// What time it was when the host looked last.
pub const CLOCK: Bucket = Bucket( "clock" );

/// The images that are built, by the version of the lambda.
pub const IMAGES: Bucket = Bucket( "images" );

/// The public halves of what backups are sealed to, and what the owner still has to confirm.
pub const BACKUP_KEYS: Bucket = Bucket( "backup_keys" );
/// Each backup, and beside it the names of the files that it needs.
pub const BACKUPS: Bucket = Bucket( "backups" );
/// What was sent to the place of the backups, by its name there.
pub const BACKUP_FILES: Bucket = Bucket( "backup_files" );
/// The last update of the host that went back.
pub const UPDATES: Bucket = Bucket( "updates" );

/// What needs the owner, since when, and what was told of it.
pub const ALERTS: Bucket = Bucket( "alerts" );
/// The browsers that somebody removed, by the session that they had.
pub const REMOVED_DEVICES: Bucket = Bucket( "removed_devices" );
/// The messages that a sender did not take yet.
pub const MESSAGES: Bucket = Bucket( "messages" );
/// Who did what, by the time.
pub const ACTIVITY: Bucket = Bucket( "activity" );
/// The lambdas that failed several times in a row.
pub const FAILING: Bucket = Bucket( "failing" );
/// What `host start-over` took away and can put back.
pub const SET_ASIDE: Bucket = Bucket( "set_aside" );
/// The files that were made for the owner to take along, and those that the owner brought.
pub const EXPORTS: Bucket = Bucket( "exports" );
pub const IMPORTS: Bucket = Bucket( "imports" );
/// Keys for scripts and for what runs elsewhere, each by its own ID.
pub const API_KEYS: Bucket = Bucket( "api_keys" );
/// The notifications of each person, by the person and an ID that grows with the time.
pub const NOTICES: Bucket = Bucket( "notices" );
/// How many of them each person has not read. Whoever has read all is not in it.
pub const NOTICES_UNREAD: Bucket = Bucket( "notices_unread" );
/// Those that are on their way, one for each sender.
pub const NOTICES_WAITING: Bucket = Bucket( "notices_waiting" );
/// What each person chose for them.
/// The outside services that somebody connected, below the account.
pub const CONNECTED: Bucket = Bucket( "connected" );
/// How often the key of a service was handed out today, below whose it is.
pub const SERVICE_COUNTS: Bucket = Bucket( "service_counts" );
/// The public sites of each app.
pub const SITES: Bucket = Bucket( "sites" );
/// By the site and the number: what a kept version is, and what it has.
pub const SITE_VERSIONS: Bucket = Bucket( "site_versions" );
pub const SITE_MANIFESTS: Bucket = Bucket( "site_manifests" );
/// Updates of sites that are not live yet, and what each of them changes.
pub const SITE_UPDATES: Bucket = Bucket( "site_updates" );
pub const SITE_CHANGES: Bucket = Bucket( "site_changes" );
/// By the site and the hash: a file that is kept for it.
pub const SITE_FILES: Bucket = Bucket( "site_files" );
pub const NOTICE_CHOICES: Bucket = Bucket( "notice_choices" );
/// What somebody was told that still lasts.
pub const NOTICES_TOLD: Bucket = Bucket( "notices_told" );
/// The browsers that show them, by the session.
pub const PUSH_DEVICES: Bucket = Bucket( "push_devices" );
/// The key of the portal, in a packed app that has one.
#[ cfg( feature = "portal" ) ]
pub const PORTAL: Bucket = Bucket( "portal" );

/// Every bucket of host.db.
pub const HOST_BUCKETS: [ Bucket; 82 + cfg!( feature = "portal" ) as usize ] = [
	PEOPLE ,
	ACCOUNTS ,
	INSTANCES ,
	SESSIONS ,
	REMOVED_DEVICES ,
	LINKS ,
	APPS ,
	PIECES ,
	ALIASES ,
	VERSIONS ,
	REPOS ,
	RELEASES ,
	OWNER_LISTS ,
	HOLDERS ,
	ACCOUNT_KEYS ,
	ACCOUNT_PUBLIC ,
	PERSON_LISTS ,
	PERSON_HOLDERS ,
	PERSON_KEYS ,
	PERSON_RECOVERY ,
	OWNER_RECOVERY ,
	WENT ,
	CARRIES ,
	MERGES ,
	UNIONS ,
	INSTANCE_LINKS ,
	OFFERS ,
	MIRRORS ,
	PICKS ,
	PERSON_PUBLIC ,
	KNOWN_PEOPLE ,
	VOUCHERS ,
	INVITES ,
	GONE_ACCOUNTS ,
	APP_RIGHTS ,
	LAST_OPENED ,
	APP_KEYS ,
	SECONDS ,
	PASSWORDS ,
	PASSKEYS ,
	LOOKS ,
	LAMBDA_TIMES ,
	IMAGES ,
	REMOVED ,
	SETTING_CHANGES ,
	PEOPLE_CHANGES ,
	USAGE ,
	LAST_USED ,
	FAILED_CALLS ,
	REPORTS ,
	REPORT_PICTURES ,
	ASKS ,
	NOTES ,
	NOTES_CLOSED ,
	MAINTENANCE ,
	CLOCK ,
	BACKUP_KEYS ,
	BACKUPS ,
	BACKUP_FILES ,
	UPDATES ,
	ALERTS ,
	MESSAGES ,
	ACTIVITY ,
	FAILING ,
	SET_ASIDE ,
	EXPORTS ,
	IMPORTS ,
	API_KEYS ,
	NOTICES ,
	NOTICES_UNREAD ,
	NOTICES_WAITING ,
	CONNECTED ,
	SERVICE_COUNTS ,
	SITES ,
	SITE_VERSIONS ,
	SITE_MANIFESTS ,
	SITE_UPDATES ,
	SITE_CHANGES ,
	SITE_FILES ,
	NOTICE_CHOICES ,
	NOTICES_TOLD ,
	PUSH_DEVICES ,
	#[ cfg( feature = "portal" ) ]
	PORTAL ,
];
/// Every bucket of an instance's database. The values in `BODIES` are no records.
pub const INSTANCE_BUCKETS: [ Bucket; 61 ] = [
	CARRIED ,
	OFFERED ,
	MIRROR_DOCS ,
	MIRROR_WAITING ,
	COLLECTIONS ,
	DOC_META ,
	DOC_BODY ,
	DOC_IDS ,
	DOC_INDEX ,
	DOC_CHANGES ,
	COPIES ,
	COPY_BODY ,
	TO_DELETE ,
	FILES ,
	FILES_OF_DOC ,
	PERMITS ,
	ACTIONS ,
	ACTION_PARTS ,
	ACTION_NOTES ,
	ACTIONS_BY ,
	ACTIONS_OF_DOC ,
	ACTION_STACKS ,
	ACTION_NUMBERS ,
	RETRY_KEYS ,
	RETRY_TIMES ,
	ONCE ,
	ONCE_TIMES ,
	LOCK_NUMBERS ,
	JOBS ,
	JOB_DATA ,
	GONE_EARLY ,
	IMPORTED ,
	HANDING_OVER ,
	LISTS ,
	LIST_HEADS ,
	LIST_KEYS ,
	LIST_OLDER ,
	ESCROW ,
	RIGHTS ,
	RIGHTS_LISTS ,
	KEY_SUBKEYS ,
	LISTS_OF ,
	GUESTS ,
	STANDS ,
	GROUPS_JOINED ,
	GROUP_DOCS ,
	SHARED_BEFORE ,
	LIST_CHANGES ,
	LIST_NUMBERS ,
	LOST ,
	OPEN_LINKS ,
	OPEN_LINK_KEYS ,
	BOXES ,
	BOX_ENTRIES ,
	BOX_TIMES ,
	SCHEDULES ,
	SCHEDULES_DUE ,
	ALWAYS ,
	ALWAYS_NOTES ,
	CALLBACKS ,
	HOOKS ,
];

const LOG_BUCKETS: [ Bucket; 2 ] = [ LINES , LOG_SIZES ];

/// The buckets whose values are sealed with the key of their own doc.
const BODIES: [ Bucket; 2 ] = [ DOC_BODY , COPY_BODY ];

/// The host's own database in the data folder.
pub const HOST_FILE: &str = "host.db";

/// It is in the data folder while databases of an old and a new `secret.key` are there.
pub const MARKER: &str = "new-key";

/// Where data is made that is put back, in the data folder, and what says there that it is being
/// moved to its place.
pub const MAKING: &str = "restoring";
pub const MOVING: &str = "moving";

/// How long to wait for those who still read a file that failed.
const LET_GO: Duration = Duration::from_millis( 200 );

/// How much of a database is kept in memory, at most.
const CACHE: usize = 16 * 1024 * 1024;

impl Bucket {
	#[ must_use ]
	pub fn name( self ) -> &'static str {
		self.0
	}

	fn table( self ) -> TableDefinition<'static , &'static [ u8 ] , &'static [ u8 ]> {
		TableDefinition::new( self.0 )
	}
}

/// One open file. Only one process can have it open.
#[ derive( Debug ) ]
pub struct Database {
	path: PathBuf ,
	buckets: Vec<Bucket> ,
	/// Another one takes its place when it is made smaller. Whoever reads the old one then
	/// keeps it until they are done. There is none after an error of the disk, because redb
	/// then refuses everything until the file is opened again.
	file: RwLock<Option<Arc<redb::Database>>> ,
	/// Held by whoever writes, so that nothing is written to a file that is being replaced.
	writing: Mutex<()> ,
	key: RecordKey ,
	turns: Turns ,
	/// Tells that something was saved that an open page may want to know of.
	feed: watch::Sender<()> ,
}

/// The folder of one instance.
#[ must_use ]
pub fn instance_dir( data_dir: &Path , id: Uuid ) -> PathBuf {
	data_dir.join( "instances" ).join( id.to_string() )
}

/// Makes a folder that only this user can enter, and those above it.
///
/// # Errors
///
/// If it cannot be made.
pub fn private_folder( path: &Path ) -> io::Result<()> {
	DirBuilder::new().recursive( true ).mode( 0o700 ).create( path )
}

impl Database {
	/// Opens the host's own database, and makes it if there is none.
	///
	/// # Errors
	///
	/// If another host has it open, or `secret.key` is not the one it was made
	/// with.
	pub fn open_host( data_dir: &Path , keys: &HostKeys ) -> Result<Self> {
		ensure!(
			!data_dir.join( MARKER ).exists() ,
			"changing secret.key was ended in the middle. Run docker/host.sh new-secret-key again"
		);
		let making = data_dir.join( MAKING );
		ensure!(
			!( making.join( MOVING ).exists() && making.join( HOST_FILE ).exists() ) ,
			"putting the data back was ended in the middle. Run docker/restore.sh again"
		);
		// Only the empty folder was left of that. With it, the next one would seem to be done already.
		if making.join( MOVING ).exists() && data_dir.join( HOST_FILE ).exists() {
			fs::remove_dir_all( &making )?;
		}
		Self::open( &data_dir.join( HOST_FILE ) , &keys.records , &HOST_BUCKETS )
	}

	/// Opens the database of one instance, and makes it if there is none.
	///
	/// # Errors
	///
	/// As `open_host`.
	pub fn open_instance( data_dir: &Path , id: Uuid , keys: &InstanceKeys ) -> Result<Self> {
		let path = instance_dir( data_dir , id ).join( "instance.db" );
		Self::open( &path , &keys.records , &INSTANCE_BUCKETS )
	}

	/// Opens the database of the logs, and makes it if there is none. It is one of its own, so
	/// that many lines do not hold up docs.
	///
	/// # Errors
	///
	/// As `open_host`.
	pub fn open_logs( data_dir: &Path , keys: &HostKeys ) -> Result<Self> {
		Self::open( &data_dir.join( "logs.db" ) , &keys.logs , &LOG_BUCKETS )
	}

	fn open( path: &Path , key: &RecordKey , buckets: &[ Bucket ] ) -> Result<Self> {
		let open = || -> Result<Self> {
			private_folder( path.parent().context( "it has no folder" )? )?;
			let file = make_file( path )?;
			let tx = file.begin_write()?;
			for bucket in buckets {
				tx.open_table( bucket.table() )?;
			}
			tx.commit()?;
			// The host stopped while it made this.
			match fs::remove_file( smaller( path ) ) {
				Err( error ) if error.kind() != io::ErrorKind::NotFound => {
					return Err( error.into() );
				}
				_ => {}
			}
			let database = Self {
				path: path.to_owned() ,
				buckets: buckets.to_vec() ,
				file: RwLock::new( Some( Arc::new( file ) ) ) ,
				writing: Mutex::default() ,
				key: key.clone() ,
				turns: Turns::new( 1 ) ,
				feed: watch::Sender::new( () ) ,
			};
			database.check_key( buckets )?;
			Ok( database )
		};
		open().with_context( || path.display().to_string() )
	}

	/// Opens one record of each bucket, so that a wrong `secret.key` stops the start and not the
	/// first person who signs in. If any of them opens, the key is right, and one that does not is
	/// only damaged.
	fn check_key( &self , buckets: &[ Bucket ] ) -> Result<()> {
		self.view( |tx| {
			let ( mut opened , mut closed ) = ( 0 , 0 );
			for bucket in buckets.iter().filter( |bucket| !BODIES.contains( bucket ) ) {
				for ( place , sealed ) in tx.sealed( *bucket , &[] , None , 1 )? {
					match open_record( &self.key , bucket.0 , &place , &sealed ) {
						Ok( _ ) => opened += 1 ,
						Err( _ ) => closed += 1 ,
					}
				}
			}
			ensure!(
				closed == 0 || opened > 0 ,
				"this secret.key does not open it. Put back the secret.key it was made with"
			);
			Ok( () )
		})
	}

	/// The bucket with a name, if this database has it.
	pub( crate ) fn bucket( &self , name: &str ) -> Option<Bucket> {
		self.buckets.iter().copied().find( |bucket| bucket.0 == name )
	}

	/// Goes through every record of every bucket, and says which does not open or is no record.
	/// It gives how many there are.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn check_all( &self , mut wrong: impl FnMut( Bucket , &[ u8 ] ) ) -> Result<u64> {
		let tx = self.file()?.begin_read()?;
		let mut count = 0;
		for bucket in &self.buckets {
			for entry in tx.open_table( bucket.table() )?.iter()? {
				let ( place , value ) = entry?;
				count += 1;
				let opens = BODIES.contains( bucket )
					|| open_record( &self.key , bucket.0 , place.value() , value.value() )
						.is_ok_and( |raw| serde_json::from_slice::<IgnoredAny>( &raw ).is_ok() );
				if !opens {
					wrong( *bucket , place.value() );
				}
			}
		}
		Ok( count )
	}

	/// Reads. What it sees does not change while it runs.
	///
	/// # Errors
	///
	/// Those of `work`, and those of the disk.
	pub fn view<T>( &self , work: impl FnOnce( &Tx ) -> Result<T> ) -> Result<T> {
		self.mending( |file| {
			work( &Tx { inner: Inner::Read( file.begin_read()? ) , key: self.key.clone() } )
		})
	}

	/// Waits until nobody else saves docs, which can take a while. There is no turn if it takes
	/// too long.
	#[ must_use ]
	pub fn turn( &self , asker: Asker , longest: Duration ) -> Option<Turn<'_>> {
		self.turns.take( asker , longest ).ok()
	}

	/// Reads and writes. Only one runs at a time, so what it read is still true
	/// when it writes. An error undoes all of it.
	///
	/// # Errors
	///
	/// Those of `work`, and those of the disk.
	pub fn update<T>( &self , work: impl FnOnce( &WriteTx ) -> Result<T> ) -> Result<T> {
		let _writing = self.writing();
		#[ cfg( test ) ]
		let _reading = reading::begin();
		self.mending( |file| {
			let tx =
				Tx { inner: Inner::Write( file.begin_write()?.into() ) , key: self.key.clone() };
			let tx = WriteTx( tx , Cell::new( false ) , Cell::new( 0 ) );
			let result = work( &tx )?;
			// Without the commit, dropping it undoes everything.
			if let Inner::Write( inner ) = tx.0.inner {
				inner.commit()?;
				if tx.1.get() {
					self.feed.send_replace( () );
				}
			}
			Ok( result )
		})
	}

	/// Hears of each time that something was saved which can change what a page shows.
	#[ must_use ]
	pub fn feed( &self ) -> watch::Receiver<()> {
		self.feed.subscribe()
	}

	/// Uses the open file, and lets go of it if the disk failed. The next one to use the
	/// database opens it again, with all that was saved.
	fn mending<T>( &self , work: impl FnOnce( &redb::Database ) -> Result<T> ) -> Result<T> {
		let file = self.file()?;
		let done = work( &file );
		if done.as_ref().is_err_and( is_of_disk ) {
			let mut now = self.file.write().unwrap_or_else( PoisonError::into_inner );
			if now.take_if( |now| Arc::ptr_eq( now , &file ) ).is_some() {
				log!( "[error] the disk failed. {} is opened again" , self.path.display() );
			}
		}
		done
	}
}

/// A database as it was at one moment. Whatever is written later does not show in it.
pub struct Snapshot {
	tx: Tx ,
	buckets: Vec<Bucket> ,
	/// Another file can take its place meanwhile. It goes after what reads it.
	_file: Arc<redb::Database> ,
}

impl Snapshot {
	#[ must_use ]
	pub fn tx( &self ) -> &Tx {
		&self.tx
	}

	#[ must_use ]
	pub fn buckets( &self ) -> &[ Bucket ] {
		&self.buckets
	}

	/// Goes through a bucket in order, with each value as it is sealed.
	///
	/// # Errors
	///
	/// Those of `work`, and those of the disk.
	pub fn each(
		&self ,
		bucket: Bucket ,
		mut work: impl FnMut( &[ u8 ] , &[ u8 ] ) -> Result<()> ,
	) -> Result<()> {
		let Inner::Read( tx ) = &self.tx.inner else { return Ok( () ) };
		for entry in tx.open_table( bucket.table() )?.iter()? {
			let ( place , value ) = entry?;
			work( place.value() , value.value() )?;
		}
		Ok( () )
	}
}

/// How long to wait for one database before those that are held are let go again.
const HOLD: Duration = Duration::from_millis( 40 );

/// Reads several databases at one moment: nobody writes in any of them until all are open and
/// `work` is done, which has to be quick. There is nothing if they were too busy for `longest`.
///
/// # Errors
///
/// Those of `work`, and those of the disk.
pub fn at_one_moment<T>(
	databases: &[ &Database ] ,
	longest: Duration ,
	work: impl FnOnce() -> Result<T> ,
) -> Result<Option<( Vec<Snapshot> , T )>> {
	let started = Instant::now();
	// Whoever holds one of them may wait for another, so all are let go if one does not come.
	let _held = loop {
		let held: Option<Vec<_>> =
			databases.iter().map( |database| database.writing_within( HOLD ) ).collect();
		match held {
			Some( held ) => break held ,
			None if started.elapsed() > longest => return Ok( None ) ,
			None => thread::sleep( Duration::from_millis( 5 ) ) ,
		}
	};
	let open = |database: &&Database| {
		let file = database.file()?;
		let tx = Tx { inner: Inner::Read( file.begin_read()? ) , key: database.key.clone() };
		Ok( Snapshot { tx , buckets: database.buckets.clone() , _file: file } )
	};
	let snapshots = databases.iter().map( open ).collect::<Result<_>>()?;
	Ok( Some( ( snapshots , work()? ) ) )
}

/// What a check changes in the database of the test instance can be undone.
impl Database {
	/// Remembers everything as it is now, also through a stop of the host.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn remember( &self ) -> Result<()> {
		let _writing = self.writing();
		let tx = self.file()?.begin_write()?;
		tx.persistent_savepoint()?;
		Ok( tx.commit()? )
	}

	/// Whether there is something to go back to, because a check is running.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn is_remembered( &self ) -> Result<bool> {
		let _writing = self.writing();
		let tx = self.file()?.begin_write()?;
		let is_remembered = tx.list_persistent_savepoints()?.next().is_some();
		tx.abort()?;
		Ok( is_remembered )
	}

	/// Goes back to what `remember` has seen, and says whether there was something.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn undo( &self ) -> Result<bool> {
		let ( _writing , file ) = ( self.writing() , self.file()? );
		let mut tx = file.begin_write()?;
		let saved: Vec<_> = tx.list_persistent_savepoints()?.collect();
		let Some( first ) = saved.iter().min() else { return Ok( false ) };
		let savepoint = tx.get_persistent_savepoint( *first )?;
		tx.restore_savepoint( &savepoint )?;
		tx.commit()?;
		drop( savepoint );
		let tx = file.begin_write()?;
		for id in tx.list_persistent_savepoints()?.collect::<Vec<_>>() {
			tx.delete_persistent_savepoint( id )?;
		}
		tx.commit()?;
		Ok( true )
	}
}

/// Another `secret.key` needs every record sealed again.
impl Database {
	/// Makes an empty one beside that of the host, for these keys. There is nothing left of an
	/// earlier one.
	pub( crate ) fn beside_host( data_dir: &Path , keys: &HostKeys ) -> Result<Self> {
		Self::beside( &data_dir.join( HOST_FILE ) , &keys.records , &HOST_BUCKETS )
	}

	pub( crate ) fn beside_logs( data_dir: &Path , keys: &HostKeys ) -> Result<Self> {
		Self::beside( &data_dir.join( "logs.db" ) , &keys.logs , &LOG_BUCKETS )
	}

	pub( crate ) fn beside_instance( data_dir: &Path , id: Uuid , keys: &InstanceKeys ) -> Result<Self> {
		let path = instance_dir( data_dir , id ).join( "instance.db" );
		Self::beside( &path , &keys.records , &INSTANCE_BUCKETS )
	}

	fn beside( path: &Path , key: &RecordKey , buckets: &[ Bucket ] ) -> Result<Self> {
		let path = smaller( path );
		match fs::remove_file( &path ) {
			Err( error ) if error.kind() != io::ErrorKind::NotFound => return Err( error.into() ) ,
			_ => {}
		}
		Self::open( &path , key , buckets )
	}
}

/// A database only grows by itself. What is deleted leaves room in it for later.
impl Database {
	/// Copies everything into a smaller file if more than half of this one is empty, and says
	/// how many bytes that gave back. Whoever wants to write waits for it. Nobody else notices.
	///
	/// # Errors
	///
	/// Those of the disk. Then everything is as it was.
	pub fn shrink( &self , least: u64 ) -> Result<u64> {
		let _writing = self.writing();
		let ( file , before ) = ( self.file()? , fs::metadata( &self.path )?.len() );
		if before < least {
			return Ok( 0 );
		}
		let tx = file.begin_write()?;
		let stats = tx.stats()?;
		let in_use = stats.allocated_pages() * stats.page_size() as u64;
		// It would not be possible to go back to what is remembered.
		let is_remembered = tx.list_persistent_savepoints()?.next().is_some();
		tx.abort()?;
		if is_remembered || in_use > before / 2 {
			return Ok( 0 );
		}
		let new_path = smaller( &self.path );
		let copy = || -> Result<Option<redb::Database>> {
			let new = make_file( &new_path )?;
			let ( from , to ) = ( file.begin_read()? , new.begin_write()? );
			for bucket in &self.buckets {
				let ( old , mut table ) =
					( from.open_table( bucket.table() )? , to.open_table( bucket.table() )? );
				for entry in old.iter()? {
					let ( place , value ) = entry?;
					table.insert( place.value() , value.value() )?;
				}
			}
			to.commit()?;
			if fs::metadata( &new_path )?.len() >= before {
				return Ok( None );
			}
			fs::rename( &new_path , &self.path )?;
			Ok( Some( new ) )
		};
		let new = match copy() {
			Ok( Some( new ) ) => new ,
			other => {
				let _ = fs::remove_file( &new_path );
				return other.map( |_| 0 );
			}
		};
		// From the rename on, the old file has no name any more. Whatever fails after it, nothing
		// may be written there.
		*self.file.write().unwrap_or_else( PoisonError::into_inner ) = Some( Arc::new( new ) );
		sync_folder( &self.path )?;
		Ok( before.saturating_sub( fs::metadata( &self.path )?.len() ) )
	}

	fn file( &self ) -> Result<Arc<redb::Database>> {
		if let Some( file ) = &*self.file.read().unwrap_or_else( PoisonError::into_inner ) {
			return Ok( Arc::clone( file ) );
		}
		let mut file = self.file.write().unwrap_or_else( PoisonError::into_inner );
		if let Some( file ) = &*file {
			return Ok( Arc::clone( file ) );
		}
		// Whoever still reads the old one has it locked.
		let started = Instant::now();
		let new = loop {
			match open_file( &self.path ) {
				Err( DatabaseError::DatabaseAlreadyOpen ) if started.elapsed() < LET_GO => {
					thread::sleep( Duration::from_millis( 5 ) );
				}
				other => break other.with_context( || self.path.display().to_string() )? ,
			}
		};
		Ok( Arc::clone( file.insert( Arc::new( new ) ) ) )
	}

	fn writing( &self ) -> MutexGuard<'_ , ()> {
		self.writing.lock().unwrap_or_else( PoisonError::into_inner )
	}

	fn writing_within( &self , longest: Duration ) -> Option<MutexGuard<'_ , ()>> {
		let started = Instant::now();
		loop {
			match self.writing.try_lock() {
				Ok( held ) => return Some( held ) ,
				Err( TryLockError::Poisoned( held ) ) => return Some( held.into_inner() ) ,
				Err( TryLockError::WouldBlock ) if started.elapsed() > longest => return None ,
				Err( TryLockError::WouldBlock ) => thread::sleep( Duration::from_micros( 200 ) ) ,
			}
		}
	}
}

/// Where another copy of a database is while it is made.
pub( crate ) fn smaller( path: &Path ) -> PathBuf {
	path.with_extension( "db.new" )
}

/// Opens a file, which only this user can read, and makes it if there is none.
fn make_file( path: &Path ) -> Result<redb::Database> {
	OpenOptions::new().append( true ).create( true ).mode( 0o600 ).open( path )?;
	match open_file( path ) {
		Err( DatabaseError::DatabaseAlreadyOpen ) => {
			Err( anyhow!( "another host is already using it" ) )
		}
		other => Ok( other? ) ,
	}
}

/// Whether a host has the data in a folder open now.
#[ must_use ]
pub fn is_in_use( data_dir: &Path ) -> bool {
	let path = data_dir.join( HOST_FILE );
	path.exists() && matches!( open_file( &path ) , Err( DatabaseError::DatabaseAlreadyOpen ) )
}

fn open_file( path: &Path ) -> Result<redb::Database , DatabaseError> {
	redb::Builder::new().set_cache_size( CACHE ).create( path )
}

/// Whether redb met an error of the disk. After one, it refuses everything.
fn is_of_disk( error: &anyhow::Error ) -> bool {
	let is_one =
		|error: &StorageError| matches!( error , StorageError::Io( _ ) | StorageError::PreviousIo );
	error.chain().any( |error| {
		if let Some( error ) = error.downcast_ref::<StorageError>() {
			is_one( error )
		} else if let Some( TableError::Storage( error ) ) = error.downcast_ref() {
			is_one( error )
		} else if let Some( TransactionError::Storage( error ) ) = error.downcast_ref() {
			is_one( error )
		} else if let Some( CommitError::Storage( error ) ) = error.downcast_ref() {
			is_one( error )
		} else {
			false
		}
	})
}

enum Inner {
	Read( ReadTransaction ) ,
	Write( Box<WriteTransaction> ) ,
}

/// One transaction. Everything it sees is from the same moment.
pub struct Tx {
	inner: Inner ,
	key: RecordKey ,
}

type Sealed = Vec<( Vec<u8> , Vec<u8> )>;

impl Tx {
	/// Reads a record, if there is one.
	///
	/// # Errors
	///
	/// If it does not open or is not such a record.
	pub fn get<T: DeserializeOwned>( &self , bucket: Bucket , place: &[ u8 ] ) -> Result<Option<T>> {
		self.raw( bucket , place )?.map( |sealed| self.read( bucket , place , &sealed ) ).transpose()
	}

	/// Reads the records whose place starts with `prefix` and comes after `after`,
	/// in order, and `most` of them at most.
	///
	/// # Errors
	///
	/// As `get`.
	pub fn list<T: DeserializeOwned>(
		&self ,
		bucket: Bucket ,
		prefix: &[ u8 ] ,
		after: Option<&[ u8 ]> ,
		most: usize ,
	) -> Result<Vec<( Vec<u8> , T )>> {
		self.sealed( bucket , prefix , after , most )?
			.into_iter()
			.map( |( place , sealed )| {
				let value = self.read( bucket , &place , &sealed )?;
				Ok( ( place , value ) )
			})
			.collect()
	}

	/// Reads every record of a bucket.
	///
	/// # Errors
	///
	/// As `get`.
	pub fn all<T: DeserializeOwned>( &self , bucket: Bucket ) -> Result<Vec<( Vec<u8> , T )>> {
		self.list( bucket , &[] , None , usize::MAX )
	}

	/// Reads a doc's body as it was sealed with the doc's own key, if there is
	/// one.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn body( &self , place: &[ u8 ] ) -> Result<Option<Vec<u8>>> {
		self.raw( DOC_BODY , place )
	}

	/// The same for an earlier state of a doc.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn old_body( &self , place: &[ u8 ] ) -> Result<Option<Vec<u8>>> {
		self.raw( COPY_BODY , place )
	}

	/// Reads the last records whose place starts with `prefix` and comes before `before`, the
	/// last one first, and `most` of them at most.
	///
	/// # Errors
	///
	/// As `get`.
	pub fn list_back<T: DeserializeOwned>(
		&self ,
		bucket: Bucket ,
		prefix: &[ u8 ] ,
		before: Option<&[ u8 ]> ,
		most: usize ,
	) -> Result<Vec<( Vec<u8> , T )>> {
		let found = self.sealed_back( bucket , prefix , before , most )?;
		let read = |( place , sealed ): ( Vec<u8> , Vec<u8> )| {
			let value = self.read( bucket , &place , &sealed )?;
			Ok( ( place , value ) )
		};
		found.into_iter().map( read ).collect()
	}

	/// The places alone of what `list` would give. It opens no record.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn places(
		&self ,
		bucket: Bucket ,
		prefix: &[ u8 ] ,
		after: Option<&[ u8 ]> ,
		most: usize ,
	) -> Result<Vec<Vec<u8>>> {
		let found = match &self.inner {
			Inner::Read( tx ) => {
				scan( &tx.open_table( bucket.table() )? , prefix , after , most , |_| () )
			}
			Inner::Write( tx ) => {
				scan( &tx.open_table( bucket.table() )? , prefix , after , most , |_| () )
			}
		};
		Ok( found?.into_iter().map( |( place , () )| place ).collect() )
	}

	/// The places alone of what `list_back` would give.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn places_back(
		&self ,
		bucket: Bucket ,
		prefix: &[ u8 ] ,
		before: Option<&[ u8 ]> ,
		most: usize ,
	) -> Result<Vec<Vec<u8>>> {
		let found = match &self.inner {
			Inner::Read( tx ) => {
				scan_back( &tx.open_table( bucket.table() )? , prefix , before , most , |_| () )
			}
			Inner::Write( tx ) => {
				scan_back( &tx.open_table( bucket.table() )? , prefix , before , most , |_| () )
			}
		};
		Ok( found?.into_iter().map( |( place , () )| place ).collect() )
	}

	/// What the records take whose place starts with `prefix`, in bytes. It opens none.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn size_of( &self , bucket: Bucket , prefix: &[ u8 ] ) -> Result<u64> {
		match &self.inner {
			Inner::Read( tx ) => add_up( &tx.open_table( bucket.table() )? , prefix ) ,
			Inner::Write( tx ) => add_up( &tx.open_table( bucket.table() )? , prefix ) ,
		}
	}

	fn read<T: DeserializeOwned>( &self , bucket: Bucket , place: &[ u8 ] , sealed: &[ u8 ] ) -> Result<T> {
		#[ cfg( test ) ]
		if matches!( self.inner , Inner::Write( _ ) ) {
			reading::saw( bucket , place );
		}
		let read = || -> Result<T> {
			Ok( serde_json::from_slice( &open_record( &self.key , bucket.0 , place , sealed )? )? )
		};
		read().with_context( || format!( "a record in {}" , bucket.0 ) )
	}

	fn raw( &self , bucket: Bucket , place: &[ u8 ] ) -> Result<Option<Vec<u8>>> {
		// Each table has to live as long as what was found in it.
		match &self.inner {
			Inner::Read( tx ) => {
				let table = tx.open_table( bucket.table() )?;
				Ok( table.get( place )?.map( |value| value.value().to_vec() ) )
			}
			Inner::Write( tx ) => {
				let table = tx.open_table( bucket.table() )?;
				Ok( table.get( place )?.map( |value| value.value().to_vec() ) )
			}
		}
	}

	/// Writes the records that `wants` says into another database under its key, and then does
	/// `last` there. All of it happens, or nothing.
	pub( crate ) fn write_anew(
		&self ,
		to: &Database ,
		wants: impl Fn( Bucket , &[ u8 ] ) -> bool ,
		last: impl FnOnce( &WriteTx ) -> Result<()> ,
	) -> Result<()> {
		to.update( |tx| {
			self.write_into( to , tx , wants )?;
			last( tx )
		})
	}

	/// The same in a transaction of the other database that is there already.
	pub( crate ) fn write_into(
		&self ,
		to: &Database ,
		tx: &WriteTx ,
		wants: impl Fn( Bucket , &[ u8 ] ) -> bool ,
	) -> Result<()> {
		let Inner::Read( from ) = &self.inner else {
			return Err( anyhow!( "only what is saved can be written anew" ) );
		};
		for bucket in &to.buckets {
			let mut table = tx.transaction()?.open_table( bucket.table() )?;
			for entry in from.open_table( bucket.table() )?.iter()? {
				let ( place , value ) = entry?;
				let ( place , value ) = ( place.value() , value.value() );
				if !wants( *bucket , place ) {
					continue;
				}
				if BODIES.contains( bucket ) {
					table.insert( place , value )?;
					continue;
				}
				let raw = open_record( &self.key , bucket.0 , place , value )
					.with_context( || format!( "a record in {}" , bucket.0 ) )?;
				table.insert( place , &seal_record( &to.key , bucket.0 , place , &raw )[ .. ] )?;
			}
		}
		Ok( () )
	}

	/// The same with each value as it is sealed.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn sealed(
		&self ,
		bucket: Bucket ,
		prefix: &[ u8 ] ,
		after: Option<&[ u8 ]> ,
		most: usize ,
	) -> Result<Sealed> {
		match &self.inner {
			Inner::Read( tx ) => {
				scan( &tx.open_table( bucket.table() )? , prefix , after , most , <[ u8 ]>::to_vec )
			}
			Inner::Write( tx ) => {
				scan( &tx.open_table( bucket.table() )? , prefix , after , most , <[ u8 ]>::to_vec )
			}
		}
	}

	fn sealed_back(
		&self ,
		bucket: Bucket ,
		prefix: &[ u8 ] ,
		before: Option<&[ u8 ]> ,
		most: usize ,
	) -> Result<Sealed> {
		match &self.inner {
			Inner::Read( tx ) => {
				scan_back( &tx.open_table( bucket.table() )? , prefix , before , most , <[ u8 ]>::to_vec )
			}
			Inner::Write( tx ) => {
				scan_back( &tx.open_table( bucket.table() )? , prefix , before , most , <[ u8 ]>::to_vec )
			}
		}
	}
}

/// Finds records by their place. `keep` says what stays in memory of each value, which can be large.
fn scan<T>(
	table: &impl ReadableTable<&'static [ u8 ] , &'static [ u8 ]> ,
	prefix: &[ u8 ] ,
	after: Option<&[ u8 ]> ,
	most: usize ,
	keep: impl Fn( &[ u8 ] ) -> T ,
) -> Result<Vec<( Vec<u8> , T )>> {
	let start = match after {
		Some( after ) if after >= prefix => Bound::Excluded( after ) ,
		_ => Bound::Included( prefix ) ,
	};
	let mut found = Vec::new();
	for entry in table.range( ( start , Bound::<&[ u8 ]>::Unbounded ) )? {
		let ( place , value ) = entry?;
		if found.len() == most || !place.value().starts_with( prefix ) {
			break;
		}
		found.push( ( place.value().to_vec() , keep( value.value() ) ) );
	}
	Ok( found )
}

fn scan_back<T>(
	table: &impl ReadableTable<&'static [ u8 ] , &'static [ u8 ]> ,
	prefix: &[ u8 ] ,
	before: Option<&[ u8 ]> ,
	most: usize ,
	keep: impl Fn( &[ u8 ] ) -> T ,
) -> Result<Vec<( Vec<u8> , T )>> {
	// The first place after all those with the prefix.
	let mut end = prefix.to_vec();
	while end.last() == Some( &u8::MAX ) {
		end.pop();
	}
	if let Some( last ) = end.last_mut() {
		*last += 1;
	}
	let end = match before {
		Some( before ) if before.starts_with( prefix ) => Bound::Excluded( before ) ,
		_ if end.is_empty() => Bound::Unbounded ,
		_ => Bound::Excluded( &end[ .. ] ) ,
	};
	let mut found = Vec::new();
	for entry in table.range( ( Bound::Included( prefix ) , end ) )?.rev().take( most ) {
		let ( place , value ) = entry?;
		found.push( ( place.value().to_vec() , keep( value.value() ) ) );
	}
	Ok( found )
}

fn add_up( table: &impl ReadableTable<&'static [ u8 ] , &'static [ u8 ]> , prefix: &[ u8 ] ) -> Result<u64> {
	let mut sum = 0;
	for entry in table.range( prefix.. )? {
		let ( place , value ) = entry?;
		if !place.value().starts_with( prefix ) {
			break;
		}
		sum += ( place.value().len() + value.value().len() ) as u64;
	}
	Ok( sum )
}

/// The buckets that say which docs there are for whom, and those that a schedule or a trigger can
/// be due by.
const FEEDS: [ Bucket; 9 ] =
	[ BOX_ENTRIES , DOC_CHANGES , LIST_CHANGES , LISTS , LISTS_OF , LOST , OPEN_LINKS , SCHEDULES , STANDS ];

/// A transaction that can also write. Everything done in it happens, or nothing. The flag says
/// whether open pages have to look, and the number how much was cleared away.
pub struct WriteTx( Tx , Cell<bool> , Cell<usize> );

impl Deref for WriteTx {
	type Target = Tx;

	fn deref( &self ) -> &Tx {
		&self.0
	}
}

impl WriteTx {
	/// Counts something that was only cleared away. What can wait for that is left to the next
	/// transaction once it is a lot, because everybody else waits meanwhile.
	pub fn count_cleared( &self ) {
		self.2.set( self.2.get() + 1 );
	}

	/// How much that is by now.
	#[ must_use ]
	pub fn cleared( &self ) -> usize {
		self.2.get()
	}

	/// Writes a record. One that is there already has to be read in the same transaction first, so that
	/// nothing is made from an old copy. The tests see to that.
	///
	/// # Errors
	///
	/// Those of the disk.
	#[ cfg_attr( test , track_caller ) ]
	pub fn put<T: Serialize>( &self , bucket: Bucket , place: &[ u8 ] , value: &T ) -> Result<()> {
		#[ cfg( test ) ]
		if self.raw( bucket , place )?.is_some() {
			reading::check( bucket , place , std::panic::Location::caller() );
		}
		self.replace( bucket , place , value )
	}

	/// Writes a record, whatever was there before. It is only for what is not made from the old one.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn replace<T: Serialize>( &self , bucket: Bucket , place: &[ u8 ] , value: &T ) -> Result<()> {
		#[ cfg( test ) ]
		reading::saw( bucket , place );
		let sealed = seal_record( &self.key , bucket.0 , place , &serde_json::to_vec( value )? );
		self.put_raw( bucket , place , &sealed )
	}

	/// Changes a record as it is now, and says whether it is there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn change<T: Serialize + DeserializeOwned>(
		&self ,
		bucket: Bucket ,
		place: &[ u8 ] ,
		work: impl FnOnce( &mut T ) ,
	) -> Result<bool> {
		let Some( mut value ) = self.get( bucket , place )? else { return Ok( false ) };
		work( &mut value );
		self.put( bucket , place , &value )?;
		Ok( true )
	}

	/// Writes a body that is already sealed with the doc's own key.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn put_body( &self , place: &[ u8 ] , sealed: &[ u8 ] ) -> Result<()> {
		self.put_raw( DOC_BODY , place , sealed )
	}

	/// The same for an earlier state of a doc.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn put_old_body( &self , place: &[ u8 ] , sealed: &[ u8 ] ) -> Result<()> {
		self.put_raw( COPY_BODY , place , sealed )
	}

	/// Removes a record or a body. It is no error if there is none.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn delete( &self , bucket: Bucket , place: &[ u8 ] ) -> Result<()> {
		self.table( bucket )?.remove( place )?;
		Ok( () )
	}

	/// Removes everything whose place starts with `prefix`.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn delete_all( &self , bucket: Bucket , prefix: &[ u8 ] ) -> Result<()> {
		let mut table = self.table( bucket )?;
		let mut places = Vec::new();
		for entry in table.range( prefix.. )? {
			let ( place , _ ) = entry?;
			if !place.value().starts_with( prefix ) {
				break;
			}
			places.push( place.value().to_vec() );
		}
		for place in places {
			table.remove( &place[ .. ] )?;
		}
		Ok( () )
	}

	/// Writes a value that is already sealed for this place, such as one of a backup.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn put_raw( &self , bucket: Bucket , place: &[ u8 ] , sealed: &[ u8 ] ) -> Result<()> {
		self.table( bucket )?.insert( place , sealed )?;
		Ok( () )
	}

	/// Opens a bucket to write to it.
	fn table( &self , bucket: Bucket ) -> Result<Table<'_ , &'static [ u8 ] , &'static [ u8 ]>> {
		if FEEDS.contains( &bucket ) {
			self.1.set( true );
		}
		Ok( self.transaction()?.open_table( bucket.table() )? )
	}

	fn transaction( &self ) -> Result<&WriteTransaction> {
		match &self.0.inner {
			Inner::Write( tx ) => Ok( tx ) ,
			Inner::Read( _ ) => Err( anyhow!( "this transaction only reads" ) ) ,
		}
	}
}

/// Sees that nothing is saved over a record that was not read in the same transaction, because an old
/// copy could undo what somebody else saved meanwhile.
#[ cfg( test ) ]
mod reading {
	use std::cell::RefCell;
	use std::collections::HashSet;
	use std::io::Write as _;
	use std::panic::Location;

	use super::Bucket;

	type Seen = HashSet<( &'static str , Vec<u8> )>;

	thread_local! {
		static SEEN: RefCell<Seen> = RefCell::default();
	}

	/// What was read before belongs to another transaction, which goes on when this one ends.
	pub struct Reading( Seen );

	impl Drop for Reading {
		fn drop( &mut self ) {
			SEEN.set( std::mem::take( &mut self.0 ) );
		}
	}

	pub fn begin() -> Reading {
		Reading( SEEN.take() )
	}

	pub fn saw( bucket: Bucket , place: &[ u8 ] ) {
		SEEN.with_borrow_mut( |seen| seen.insert( ( bucket.0 , place.to_vec() ) ) );
	}

	pub fn check( bucket: Bucket , place: &[ u8 ] , from: &Location<'_> ) {
		if SEEN.with_borrow( |seen| seen.contains( &( bucket.0 , place.to_vec() ) ) ) {
			return;
		}
		// A panic in a thread of the host would only get into its log, and the test would go on.
		let said = format!(
			"\n{from} saves over a record of {} that this transaction has not read. Read it there, or \
			use replace if the old one does not matter.\n" ,
			bucket.0
		);
		drop( std::io::stderr().write_all( said.as_bytes() ) );
		std::process::abort();
	}
}

#[ cfg( test ) ]
mod tests {
	use std::fs;
	use std::os::unix::fs::PermissionsExt as _;

	use serde::Deserialize;
	use tempfile::TempDir;

	use super::*;
	use crate::encryption::{
		CannotOpen , DocKey , Key , hash_doc_id , open_body , seal_body , wrap_doc_key ,
	};

	#[ derive( Serialize , Deserialize , Debug , PartialEq ) ]
	struct Record {
		name: String ,
	}

	fn record( name: &str ) -> Record {
		Record { name: name.to_owned() }
	}

	fn open() -> ( Database , TempDir , HostKeys ) {
		let ( dir , keys ) = ( TempDir::new().unwrap() , HostKeys::new( Key::random() ) );
		( Database::open_host( dir.path() , &keys ).unwrap() , dir , keys )
	}

	fn get( database: &Database , bucket: Bucket , place: &[ u8 ] ) -> Result<Option<Record>> {
		database.view( |tx| tx.get( bucket , place ) )
	}

	#[ test ]
	fn records() {
		let ( database , dir , keys ) = open();
		database.update( |tx| tx.put( PEOPLE , b"a" , &record( "Sam" ) ) ).unwrap();
		drop( database );
		let database = Database::open_host( dir.path() , &keys ).unwrap();
		assert_eq!( get( &database , PEOPLE , b"a" ).unwrap() , Some( record( "Sam" ) ) );
		assert_eq!( get( &database , PEOPLE , b"b" ).unwrap() , None );
		database.update( |tx| tx.delete( PEOPLE , b"a" ) ).unwrap();
		assert_eq!( get( &database , PEOPLE , b"a" ).unwrap() , None );
	}

	#[ test ]
	fn a_change_is_made_to_what_is_there_now() {
		let ( database , _dir , _keys ) = open();
		let change = || {
			let work = |one: &mut Record| *one = record( "Mia" );
			database.update( |tx| tx.change( PEOPLE , b"a" , work ) ).unwrap()
		};
		// What is gone does not come back.
		assert!( !change() );
		assert_eq!( get( &database , PEOPLE , b"a" ).unwrap() , None );
		database.update( |tx| tx.put( PEOPLE , b"a" , &record( "Sam" ) ) ).unwrap();
		assert!( change() );
		assert_eq!( get( &database , PEOPLE , b"a" ).unwrap() , Some( record( "Mia" ) ) );
	}

	#[ test ]
	fn a_mostly_empty_database_gets_smaller() {
		let ( database , dir , keys ) = open();
		let size = || fs::metadata( &database.path ).unwrap().len();
		let place = |number: u64| number.to_be_bytes();
		database
			.update( |tx| {
				let long = record( &"x".repeat( 10_000 ) );
				( 0..1000 ).try_for_each( |number| tx.put( PEOPLE , &place( number ) , &long ) )
			})
			.unwrap();
		let full = size();
		assert_eq!( database.shrink( 0 ).unwrap() , 0 );
		database
			.update( |tx| ( 10..1000 ).try_for_each( |number| tx.delete( PEOPLE , &place( number ) ) ) )
			.unwrap();
		assert_eq!( database.shrink( 1_000_000_000 ).unwrap() , 0 );
		// Others read and write all the while, and lose nothing.
		let shared = &database;
		std::thread::scope( |scope| {
			let writing = scope.spawn( || {
				for number in 0..200 {
					database
						.update( |tx| tx.put( LINKS , &place( number ) , &record( "new" ) ) )
						.unwrap();
				}
			});
			scope.spawn( move || {
				while !writing.is_finished() {
					shared
						.view( |tx| {
							let before = tx.all::<Record>( PEOPLE )?.len();
							assert_eq!( ( before , tx.all::<Record>( PEOPLE )?.len() ) , ( 10 , 10 ) );
							Ok( () )
						})
						.unwrap();
				}
			});
			assert!( database.shrink( 0 ).unwrap() > full / 2 );
		});
		assert!( size() < full / 2 && !smaller( &database.path ).exists() );
		drop( database );
		// What is left of a copy that was never finished goes.
		let left = dir.path().join( "host.db.new" );
		fs::write( &left , "half" ).unwrap();
		let database = Database::open_host( dir.path() , &keys ).unwrap();
		assert!( !left.exists() );
		assert_eq!( database.view( |tx| tx.all::<Record>( LINKS ) ).unwrap().len() , 200 );
		assert_eq!( database.view( |tx| tx.all::<Record>( PEOPLE ) ).unwrap().len() , 10 );
	}

	#[ test ]
	fn an_error_undoes_everything() {
		let ( database , _dir , _ ) = open();
		let result: Result<()> = database.update( |tx| {
			tx.put( PEOPLE , b"a" , &record( "Sam" ) )?;
			tx.put( LINKS , b"b" , &record( "link" ) )?;
			assert!( tx.get::<Record>( PEOPLE , b"a" )?.is_some() );
			Err( anyhow!( "stop" ) )
		});
		assert_eq!( result.unwrap_err().to_string() , "stop" );
		assert!( get( &database , PEOPLE , b"a" ).unwrap().is_none() );
		assert!( get( &database , LINKS , b"b" ).unwrap().is_none() );
	}

	#[ test ]
	fn lists() {
		let ( database , _dir , _ ) = open();
		database
			.update( |tx| {
				for name in [ "b1" , "a3" , "a1" , "a2" ] {
					tx.put( PEOPLE , name.as_bytes() , &record( name ) )?;
				}
				Ok( () )
			})
			.unwrap();
		for ( prefix , after , most , want ) in [
			( "" , None , 9 , vec![ "a1" , "a2" , "a3" , "b1" ] ) ,
			( "a" , None , 9 , vec![ "a1" , "a2" , "a3" ] ) ,
			( "a" , Some( "a1" ) , 9 , vec![ "a2" , "a3" ] ) ,
			( "a" , Some( "a1" ) , 1 , vec![ "a2" ] ) ,
			( "a" , Some( "a15" ) , 9 , vec![ "a2" , "a3" ] ) ,
			( "a" , Some( "a3" ) , 9 , vec![] ) ,
			( "b" , Some( "a1" ) , 9 , vec![ "b1" ] ) ,
			( "c" , None , 9 , vec![] ) ,
		] {
			let found: Vec<( Vec<u8> , Record )> = database
				.view( |tx| tx.list( PEOPLE , prefix.as_bytes() , after.map( str::as_bytes ) , most ) )
				.unwrap();
			for ( place , value ) in &found {
				assert_eq!( place , value.name.as_bytes() );
			}
			let names: Vec<_> = found.iter().map( |( _ , value )| value.name.as_str() ).collect();
			assert_eq!( names , want , "{prefix} {after:?}" );
		}
		for ( prefix , before , most , want ) in [
			( "" , None , 9 , vec![ "b1" , "a3" , "a2" , "a1" ] ) ,
			( "a" , None , 2 , vec![ "a3" , "a2" ] ) ,
			( "a" , Some( "a3" ) , 9 , vec![ "a2" , "a1" ] ) ,
			( "a" , Some( "a1" ) , 9 , vec![] ) ,
			( "\u{7f}" , None , 9 , vec![] ) ,
		] {
			let before = before.map( str::as_bytes );
			let found: Vec<( Vec<u8> , Record )> = database
				.view( |tx| tx.list_back( PEOPLE , prefix.as_bytes() , before , most ) )
				.unwrap();
			let names: Vec<_> = found.iter().map( |( _ , value )| value.name.as_str() ).collect();
			assert_eq!( names , want , "{prefix} back from {before:?}" );
		}
	}

	#[ test ]
	fn a_wrong_key_stops_the_start() {
		let ( database , dir , _ ) = open();
		database.update( |tx| tx.put( SESSIONS , b"a" , &record( "Sam" ) ) ).unwrap();
		drop( database );
		let error = Database::open_host( dir.path() , &HostKeys::new( Key::random() ) ).unwrap_err();
		assert!( format!( "{error:#}" ).contains( "secret.key" ) , "{error:#}" );
	}

	#[ test ]
	fn what_is_left_of_a_restore_goes_at_the_start() {
		let ( database , dir , keys ) = open();
		drop( database );
		let making = dir.path().join( MAKING );
		fs::create_dir( &making ).unwrap();
		fs::write( making.join( MOVING ) , b"" ).unwrap();
		fs::write( making.join( HOST_FILE ) , b"" ).unwrap();
		assert!( Database::open_host( dir.path() , &keys ).is_err() );
		fs::remove_file( making.join( HOST_FILE ) ).unwrap();
		drop( Database::open_host( dir.path() , &keys ).unwrap() );
		assert!( !making.exists() );
	}

	#[ test ]
	fn a_second_host_is_refused() {
		let ( _database , dir , keys ) = open();
		let error = Database::open_host( dir.path() , &keys ).unwrap_err();
		assert!( format!( "{error:#}" ).contains( "another host" ) , "{error:#}" );
	}

	/// A record copied to another place inside the file must not open there.
	#[ test ]
	fn a_moved_record_does_not_open() {
		let ( database , _dir , _ ) = open();
		database.update( |tx| tx.put( PEOPLE , b"a" , &record( "Sam" ) ) ).unwrap();
		database
			.update( |tx| {
				let sealed = tx.raw( PEOPLE , b"a" )?.unwrap();
				tx.put_raw( PEOPLE , b"b" , &sealed )?;
				tx.put_raw( ACCOUNTS , b"a" , &sealed )
			})
			.unwrap();
		for ( bucket , place ) in [ ( PEOPLE , b"b" ) , ( ACCOUNTS , b"a" ) ] {
			let error = get( &database , bucket , place ).unwrap_err();
			assert_eq!( error.downcast_ref() , Some( &CannotOpen ) );
		}
	}

	/// What a copy of the disk shows. The marker goes through every way of
	/// writing.
	#[ test ]
	fn the_files_show_no_text() {
		const MARKER: &str = "markertext";
		let ( host , dir , keys ) = open();
		let [ instance , collection , doc ] = [ Uuid::random() , Uuid::random() , Uuid::random() ];
		let instance_keys = keys.instance( instance );
		let database = Database::open_instance( dir.path() , instance , &instance_keys ).unwrap();
		host.update( |tx| tx.put( PEOPLE , doc.as_bytes() , &record( MARKER ) ) ).unwrap();

		let key = DocKey::random();
		let place = [ collection.as_bytes() , doc.as_bytes() ].concat();
		let hidden = hash_doc_id( &instance_keys.doc_ids , MARKER );
		let index = [ collection.as_bytes() , hidden.as_slice() ].concat();
		let body = MARKER.repeat( 100 );
		database
			.update( |tx| {
				tx.put_body( &place , &seal_body( &key , doc , 1 , body.as_bytes() ) )?;
				let wrapped = wrap_doc_key( &instance_keys.doc_keys , doc , &key );
				tx.put( DOC_META , &place , &( MARKER , wrapped ) )?;
				tx.put( DOC_IDS , &index , &doc )
			})
			.unwrap();
		database
			.view( |tx| {
				assert_eq!( tx.get( DOC_IDS , &index )? , Some( doc ) );
				let opened = open_body( &key , doc , 1 , &tx.body( &place )?.unwrap() )?;
				assert_eq!( opened , body.as_bytes() );
				assert!( tx.body( b"none" )?.is_none() );
				Ok( () )
			})
			.unwrap();
		drop( ( host , database ) );

		let folder = instance_dir( dir.path() , instance );
		assert_eq!( fs::metadata( &folder ).unwrap().permissions().mode() & 0o077 , 0 );
		for ( path , bucket ) in
			[ ( dir.path().join( HOST_FILE ) , "people" ) , ( folder.join( "instance.db" ) , "doc_meta" ) ]
		{
			assert_eq!( fs::metadata( &path ).unwrap().permissions().mode() & 0o777 , 0o600 );
			let raw = fs::read( &path ).unwrap();
			let has = |text: &str| raw.windows( text.len() ).any( |part| part == text.as_bytes() );
			assert!( has( bucket ) && !has( MARKER ) , "{}" , path.display() );
		}
	}
}
