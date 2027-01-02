//! Reads the host's `config.yaml` and its `secret.key`.
//!
//! An unknown key is a warning and a wrong value stops the start, each with its
//! line number. Nothing reads environment variables.

mod command;
pub mod edit;
mod network;
pub( crate ) mod reader;
mod secret;
mod services;
#[ cfg( test ) ]
pub( crate ) mod tests;
pub( crate ) mod units;
pub mod write;

use std::collections::BTreeMap;
use std::net::{ IpAddr , Ipv4Addr };
use std::path::{ Path , PathBuf };
use std::time::Duration;
use std::{ env , fmt , fs , io };

use anyhow::{ Context as _ , Result , bail };
use jiff::civil::Time;
use zeroize::Zeroizing;

pub use command::{ USAGE , run };
pub use network::Network;
pub use secret::load_secret;
pub use services::{ Given , KEY , KeyService , Service , ServiceKind , SignIn };
pub( crate ) use services::{ has_all , read_given };

use crate::api_keys;
use crate::names::is_plain;
use crate::outside::Hosts;
use crate::packed::is_pack;
use crate::pick::Level;
use crate::yaml::{ self , Problem };
use reader::{ Reader , Section };
use units::{ DAY , GB , HOUR , KB , MB , MINUTE , SECOND };

/// The whole `config.yaml`, checked, with its defaults filled in and its paths
/// made absolute.
#[ derive( Clone , Debug , PartialEq ) ]
pub struct Settings {
	/// `config.yaml` itself.
	pub file: PathBuf ,
	pub secret_file: PathBuf ,
	pub data_dir: PathBuf ,
	/// The folder of the socket that commands use.
	pub control_dir: PathBuf ,
	/// Such as `https://lambda.example.com`, with no / at the end.
	pub address: String ,
	/// Read from the address, never from a request.
	pub https: bool ,
	pub listen_host: IpAddr ,
	pub port: u16 ,
	pub trusted_proxies: Vec<Network> ,
	pub repos: Vec<Repo> ,
	/// What lambdas can use for somebody, by the name.
	pub services: BTreeMap<String , Service> ,
	pub sign_in_tries: u32 ,
	pub link_lasts: Duration ,
	pub signing_in: SigningIn ,
	/// What the owner picked, as the file shows it. Only what the owner signed counts.
	pub level: Option<Level> ,
	/// How long an invite works if nobody says anything else.
	pub invite_lasts: Duration ,
	pub api_keys: api_keys::Settings ,
	pub links: LinkLimits ,
	/// How many messages a page can send to others in a second.
	pub messages: u64 ,
	pub doc_size: u64 ,
	pub call_size: u64 ,
	pub batch_size: u64 ,
	/// How much of a file is in one piece.
	pub piece_size: u64 ,
	/// The largest note of a job, in bytes.
	pub note_size: u64 ,
	/// The longest that a job can ask to run.
	pub longest_job: Duration ,
	pub disk: u64 ,
	/// How much of it images and the caches of builds may take.
	pub images: u64 ,
	pub sandboxes: Sandboxes ,
	pub builds: Builds ,
	pub people: PeopleLimits ,
	pub logs: LogLimits ,
	/// How long a lock lasts that is not renewed.
	pub locks_last: Duration ,
	/// What lambdas that never end can have.
	pub always: crate::always::Settings ,
	/// How long the result of a request with a retry key is kept.
	pub retry_keys: Duration ,
	/// How many addresses somebody can ask for access to in a day.
	pub asks_a_day: usize ,
	/// How long the counts of each day and a closed report are kept.
	pub usage: Duration ,
	pub reports: Duration ,
	/// How long an upload is kept to which nothing more comes.
	pub uploads: Duration ,
	/// How long an export can be downloaded, and how long one that arrives waits for the owner.
	pub exports: Duration ,
	/// How long a removed collection, app or repo can come back.
	pub removed: Duration ,
	pub backups: Backups ,
	pub restore_test: RestoreTest ,
	pub updating: Updating ,
	pub alerts: Alerts ,
	pub notifications: Notifications ,
	pub sites: Sites ,
	pub docker: Docker ,
	/// The SSH name of a machine with KVM, for the tests that need one.
	pub test_machine: String ,
	/// The folder of the only app, if this host came with one.
	pub pack: Option<PathBuf> ,
}

/// How much can be done through one link for people with no account.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct LinkLimits {
	/// How many requests a minute can come from each address.
	pub requests: u64 ,
	/// How many calls of lambdas a day.
	pub calls: u64 ,
}

impl Default for LinkLimits {
	fn default() -> Self {
		Self { requests: 120 , calls: 1000 }
	}
}

/// The machine that puts back the newest backup from time to time, and looks if all of it is there.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct RestoreTest {
	/// Its name for SSH.
	pub machine: String ,
	pub every: Duration ,
	/// How many of the backups that passed it keeps.
	pub keep: u64 ,
	/// How long it can take before the owner is told.
	pub longest: Duration ,
}

/// Who hears of what needs the owner, and who looks whether the host is up at all.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Alerts {
	pub to: Vec<Sender> ,
	/// The SSH name of the machine with `scripts/watch.sh`.
	pub watched_by: String ,
}

/// What people are told, and what brings it to them.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Notifications {
	/// Whether browsers can show them.
	pub devices: bool ,
	/// Pushover and iPB. Each person has their own key there, so `user` is empty.
	pub senders: Vec<Sender> ,
	/// How long the list has them.
	pub keep: Duration ,
	/// How long one is tried.
	pub try_for: Duration ,
	/// How many of one app go out to one person in an hour.
	pub from_one_app: u64 ,
}

/// A service that brings messages to somebody's phone. All of them take what Pushover takes.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Sender {
	pub kind: String ,
	/// Where a message is sent to.
	pub address: String ,
	pub token: Hidden ,
	pub user: Hidden ,
}

/// How another version of the host takes over.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Updating {
	/// How long private jobs have before that. They cannot go on after it.
	pub private_jobs: Duration ,
	/// How long calls have that still run.
	pub calls: Duration ,
	/// How long jobs have to save their place.
	pub jobs: Duration ,
	/// How long the new version has to show that it works.
	pub check: Duration ,
	/// How much of the disk has to stay free, in bytes.
	pub free: u64 ,
}

/// The public sites, and the program that hands them out.
#[ derive( Clone , Debug , PartialEq ) ]
pub struct Sites {
	/// Where that program answers, on `docker.bind_address`.
	pub port: u16 ,
	/// How much memory it can use, in bytes, and how many processors.
	pub memory: u64 ,
	pub cpus: String ,
	/// How many bytes a second it sends to all together, and how many requests a minute one visitor
	/// address can send.
	pub speed: u64 ,
	pub requests: u64 ,
	pub kept: crate::sites::Settings ,
}

/// Where backups go and how many stay.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Backups {
	/// A place that rclone knows, on the machine and not in the container.
	pub to: String ,
	/// The time of the day.
	pub at: Time ,
	pub keep: KeepBackups ,
	/// How old the newest one can be before the owner is told.
	pub late_after: Duration ,
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct KeepBackups {
	pub daily: u64 ,
	pub weekly: u64 ,
	pub monthly: u64 ,
}

/// From when on the owner is told what would make a lambda faster.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Slow {
	/// How many calls it had in the last 7 days.
	pub calls: usize ,
	/// How long the usual one takes.
	pub time: Duration ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Sandboxes {
	pub runner: RunnerKind ,
	/// What all of them may use together, in bytes.
	pub memory: u64 ,
	/// How much of it only lambdas get that another lambda calls.
	pub nested_memory: u64 ,
	/// How many lambdas can call one another in a row.
	pub depth: usize ,
	/// Whole processors.
	pub cpu: u64 ,
	/// What one gets whose lambda does not say.
	pub one_memory: u64 ,
	pub one_cpu: u8 ,
	/// The same for one that is WebAssembly or JavaScript, in bytes.
	pub wasm_memory: u64 ,
	/// How long one of a lambda that is new stays ready after a call.
	pub ready_for: Duration ,
	/// The longest that one stays ready after a call.
	pub ready_longest: Duration ,
	/// How many of a lambda are ready at most.
	pub ready_most: usize ,
	/// How long one that was used waits for the next call of the same person.
	pub used_for: Duration ,
	/// Addresses that are not public and that lambdas can still reach.
	pub private_addresses: Vec<Network> ,
	/// Where the host asks from which address it is seen.
	pub own_address: String ,
	/// Where the tokens and keys of each outside service are for.
	pub service_hosts: BTreeMap<String , Hosts> ,
	pub slow: Slow ,
}

/// What one build of an image may use.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Builds {
	/// The sites that it can reach.
	pub hosts: Hosts ,
	pub time: Duration ,
	/// The most that it downloads, in bytes.
	pub download: u64 ,
	/// The size of its disk, and the most that the finished image can have, in bytes.
	pub disk: u64 ,
	/// After how long an image is built again, for what is new in the one it starts from.
	pub every: Duration ,
}

/// How much of the logs is kept, in bytes.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct LogLimits {
	/// Of one page or lambda, in one instance and on one day.
	pub a_day: u64 ,
	pub all: u64 ,
}

/// Who has to show more than a link or a password to sign in.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub enum NeedsSecond {
	#[ default ]
	Nobody ,
	/// The owner, and whoever manages people anywhere.
	Admins ,
	Everyone ,
}

/// How people can sign in besides links and passkeys, and what has to come with it.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct SigningIn {
	pub passwords: bool ,
	pub second: NeedsSecond ,
	/// After this many wrong codes, none count for the time after it.
	pub wrong_codes: u64 ,
	pub codes_wait: Duration ,
}

impl Default for SigningIn {
	fn default() -> Self {
		let ( passwords , second ) = ( false , NeedsSecond::Nobody );
		Self { passwords , second , wrong_codes: 5 , codes_wait: 15 * MINUTE }
	}
}

/// What runs lambdas.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum RunnerKind {
	/// Virtual machines, in a container next to the host's.
	Firecracker ,
	/// Processes with users and folders of their own, in the container of a packed app.
	Processes ,
	/// Processes of the host itself, which is no sandbox.
	Process ,
}

/// What the running calls of one person may use together, and what they can store. The owner has
/// no such limits.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct PeopleLimits {
	/// In bytes.
	pub memory: u64 ,
	pub cpu: u64 ,
	pub running: usize ,
	/// How many more can wait.
	pub queue: usize ,
	/// For all that they keep, in bytes.
	pub storage: u64 ,
	/// How many requests their pages can send in a minute.
	pub requests: u64 ,
}

impl Default for PeopleLimits {
	fn default() -> Self {
		Self { memory: 2 * GB , cpu: 2 , running: 10 , queue: 1000 , storage: 2 * GB , requests: 600 }
	}
}

/// Where pages and lambdas come from.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Repo {
	pub name: String ,
	pub source: Source ,
	/// How often it is looked at.
	pub check_every: Duration ,
	/// What signs the webhooks that say that there is something new.
	pub webhook_secret: Option<Hidden> ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Source {
	/// A folder of this machine, for development.
	Folder( PathBuf ) ,
	/// A Git repo, with the token that a private one needs.
	Git { address: String , token: Option<Hidden> } ,
}

/// A setting that is kept out of every log.
#[ derive( Clone , PartialEq , Eq ) ]
pub struct Hidden( Zeroizing<String> );

impl Hidden {
	#[ must_use ]
	pub fn new( value: String ) -> Self {
		Self( Zeroizing::new( value ) )
	}

	#[ must_use ]
	pub fn reveal( &self ) -> &str {
		&self.0
	}
}

impl fmt::Debug for Hidden {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[hidden]" )
	}
}

/// What the scripts in docker/ need. The host itself does not use it.
#[ derive( Clone , Debug , PartialEq ) ]
pub struct Docker {
	pub bind_address: String ,
	pub network: String ,
	pub subnet: String ,
	pub gateway: String ,
	pub memory: u64 ,
	pub cpus: String ,
	pub pids: u64 ,
	/// As it is written, because the scripts run where relative paths start at the
	/// project's own folder, and a container has a fixed path of its own.
	pub data_dir: String ,
}

/// What differs between a container and any other machine.
struct Layout {
	config_file: &'static str ,
	listen_host: Ipv4Addr ,
	/// Where these are fixed. Otherwise the settings decide.
	data_dir: Option<&'static str> ,
	control_dir: Option<&'static str> ,
	/// Where the app is that a host came with.
	pack: &'static str ,
}

/// The paths that docker/run.sh mounts into, so they are not settings.
///
/// The host listens on every address of the container, because Docker's published
/// port arrives there from outside. What can be reached from outside the container
/// is decided by `docker.bind_address`. The socket is not in the data folder,
/// because a folder shared with the machine may not be able to hold one. /tmp is
/// the container's own.
#[ cfg( feature = "container" ) ]
const LAYOUT: Layout = Layout {
	config_file: "/app/config/config.yaml" ,
	listen_host: Ipv4Addr::UNSPECIFIED ,
	data_dir: Some( "/app/data" ) ,
	control_dir: Some( "/tmp/control" ) ,
	pack: "/app/pack" ,
};

/// The settings are in the folder the command runs in, the data is where they
/// say, and only this machine can reach the port.
#[ cfg( not( feature = "container" ) ) ]
const LAYOUT: Layout = Layout {
	config_file: "config/config.yaml" ,
	listen_host: Ipv4Addr::LOCALHOST ,
	data_dir: None ,
	control_dir: None ,
	pack: "pack" ,
};

/// Finishes a change of `config.yaml` that a stop of the host has cut short.
///
/// # Errors
///
/// Those of the disk.
pub fn finish_change() -> Result<()> {
	let file = env::current_dir()?.join( LAYOUT.config_file );
	let Ok( raw ) = fs::read_to_string( &file ) else { return Ok( () ) };
	// Half of a file can have lost the name of the data folder, so the usual one counts too.
	let usual = parse( "" , &file ).settings.data_dir;
	write::finish( &file , &parse( &raw , &file ).settings.data_dir )?;
	write::finish( &file , &usual )
}

/// Where the `config.yaml` is that this build uses.
///
/// # Errors
///
/// If there is no folder that this runs in.
pub fn usual_file() -> Result<PathBuf> {
	Ok( env::current_dir()?.join( LAYOUT.config_file ) )
}

/// Where the data goes that the settings in `raw` are for. They do not have to be good, and `file`
/// is where they will be.
pub( crate ) fn data_dir_of( raw: &str , file: &Path ) -> PathBuf {
	parse( raw , file ).settings.data_dir
}

/// Reads the `config.yaml` this build uses.
///
/// # Errors
///
/// As `load_file`.
pub fn load() -> Result<( Settings , Vec<Problem> )> {
	load_file( Path::new( LAYOUT.config_file ) )
}

/// Reads one `config.yaml`, and gives the warnings about it too. Relative paths in
/// it start at the folder above the one it is in, which is the project's own.
///
/// # Errors
///
/// Every mistake in the file at once, or that there is none.
pub fn load_file( path: &Path ) -> Result<( Settings , Vec<Problem> )> {
	let path = env::current_dir()?.join( path );
	let shown = path.display();
	let raw = match fs::read_to_string( &path ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => {
			bail!( "there is no config.yaml at {shown}. Make one with: host config init" );
		}
		other => other.with_context( || shown.to_string() )? ,
	};
	let parsed = parse( &raw , &path );
	if !parsed.problems.is_empty() {
		let lines: String = parsed.problems.iter().map( |one| format!( "\n  {one}" ) ).collect();
		bail!( "{shown}:{lines}" );
	}
	Ok( ( parsed.settings , parsed.warnings ) )
}

/// Says from which address it is asked, on a line of its own.
const OWN_ADDRESS: &str = "https://one.one.one.one/cdn-cgi/trace";

/// The registries of images, and where the usual tools get their packages.
const BUILD_HOSTS: [ &str; 21 ] = [
	"docker.io" ,
	"*.docker.io" ,
	"*.docker.com" ,
	"*.r2.cloudflarestorage.com" ,
	"ghcr.io" ,
	"pkg-containers.githubusercontent.com" ,
	"dl-cdn.alpinelinux.org" ,
	"deb.debian.org" ,
	"security.debian.org" ,
	"pypi.org" ,
	"files.pythonhosted.org" ,
	"registry.npmjs.org" ,
	"index.crates.io" ,
	"static.crates.io" ,
	"static.rust-lang.org" ,
	"proxy.golang.org" ,
	"sum.golang.org" ,
	"go.dev" ,
	"dl.google.com" ,
	"github.com" ,
	"*.githubusercontent.com" ,
];

struct Parsed {
	settings: Settings ,
	warnings: Vec<Problem> ,
	problems: Vec<Problem> ,
}

/// Checks the text of a `config.yaml`. `file` is where it is, and is not read.
/// Whatever is wrong has its default in the settings.
fn parse( raw: &str , file: &Path ) -> Parsed {
	let config_dir = file.parent().unwrap_or( file );
	let root = config_dir.parent().unwrap_or( config_dir );
	let reader = Reader::default();
	let node = yaml::parse( raw ).map_err( |problem| reader.add( problem ) ).ok();
	let top = reader.open( "" , node.as_ref() );
	// Without a tree there is nothing to check, and only its own mistake counts.
	let broken = node.is_none();

	let ( address , https ) = read_address( &top );

	let listen = top.child( "listen" );
	let port = u16::try_from( listen.number( "port" , 7363 , 1 , 65535 ) ).unwrap_or( 7363 );
	let trusted_proxies = read_networks( &listen , "trusted_proxies" , &[ "127.0.0.1" , "172.31.27.1" ] );
	listen.finish();

	let pack = Some( join( root , LAYOUT.pack ) ).filter( |folder| is_pack( folder ) );
	let mut repos = read_repos( &top.child( "repos" ) , root );
	if pack.is_some() {
		if !repos.is_empty() {
			top.warn(
				"repos" ,
				"is not used, because this host has only the app that it came with" ,
			);
			repos.clear();
		}
		// The instance reads them.
		top.child( "secrets" );
	}

	let kinds: &[ _ ] = if pack.is_some() { &RUNNERS } else { &RUNNERS[ ..2 ] };
	let mut sandboxes =
		read_sandboxes( &top.child( "sandboxes" ) , kinds , read_slow( &top.child( "slow_lambdas" ) ) );
	let wasm = top.child( "wasm" );
	sandboxes.wasm_memory = wasm.size( "memory" , 64 * MB , 64 * MB , 4 * GB );
	if sandboxes.wasm_memory > sandboxes.memory.saturating_sub( sandboxes.nested_memory ) {
		wasm.wrong(
			"memory" ,
			"must fit into what all sandboxes get together, without the nested part" ,
		);
	}
	wasm.finish();
	let builds = read_builds( &top.child( "builds" ) );
	let people = top.child( "people" );
	let number = |key , usual , most| {
		usize::try_from( people.number( key , usual , 1 , most ) ).unwrap_or( usize::MAX )
	};
	let people_limits = PeopleLimits {
		memory: people.size( "memory" , 2 * GB , 128 * MB , 1000 * GB ) ,
		cpu: people.number( "cpu" , 2 , 1 , 1024 ) ,
		running: number( "running" , 10 , 1000 ) ,
		// Each that waits has a thread.
		queue: number( "queue" , 1000 , 1000 ) ,
		storage: people.size( "storage" , 2 * GB , MB , 100_000 * GB ) ,
		requests: people.number( "requests" , 600 , 30 , 1_000_000 ) ,
	};
	people.finish();

	let own = top.child( "api_keys" );
	let api_keys = api_keys::Settings {
		last: own.duration( "last" , 90 * DAY , DAY , 3650 * DAY ) ,
		unused: own.duration( "unused" , 90 * DAY , DAY , 3650 * DAY ) ,
	};
	own.finish();

	let signing_in = top.child( "signing_in" );
	let sign_in_tries =
		u32::try_from( signing_in.number( "tries" , 60 , 1 , 10_000 ) ).unwrap_or( u32::MAX );
	let link_lasts = signing_in.duration( "link_lasts" , 30 * MINUTE , MINUTE , 30 * DAY );
	let usual = SigningIn::default();
	let second = match signing_in.text( "second" , "nobody" ).as_str() {
		"nobody" => NeedsSecond::Nobody ,
		"admins" => NeedsSecond::Admins ,
		"everyone" => NeedsSecond::Everyone ,
		other => {
			signing_in
				.wrong( "second" , &format!( "must be nobody, admins or everyone, not {other:?}" ) );
			NeedsSecond::Nobody
		}
	};
	let ways = SigningIn {
		passwords: signing_in.flag( "passwords" , usual.passwords ) ,
		second ,
		wrong_codes: signing_in.number( "wrong_codes" , usual.wrong_codes , 1 , 100 ) ,
		codes_wait: signing_in.duration( "codes_wait" , usual.codes_wait , MINUTE , DAY ) ,
	};
	signing_in.finish();
	let encryption = top.child( "encryption" );
	let level = encryption.has( "level" ).then( || encryption.text( "level" , "" ) );
	let level = level.and_then( |name| {
		let found = Level::read( &name );
		if found.is_none() {
			let wrong = format!( "must be private, balanced or convenient, not {name:?}" );
			encryption.wrong( "level" , &wrong );
		}
		found
	});
	encryption.finish();
	let invites = top.child( "invites" );
	let invite_lasts = invites.duration( "last" , 7 * DAY , DAY , 365 * DAY );
	invites.finish();
	let open_links = top.child( "links" );
	let links = LinkLimits {
		requests: open_links.number( "requests" , 120 , 10 , 1_000_000 ) ,
		calls: open_links.number( "calls" , 1000 , 1 , 1_000_000 ) ,
	};
	open_links.finish();
	let channels = top.child( "channels" );
	let messages = channels.number( "messages" , 20 , 1 , 1000 );
	channels.finish();

	let sizes = top.child( "sizes" );
	let doc_size = sizes.size( "doc" , MB , KB , 10 * MB );
	// `room::Part` has no room for the texts of larger ones.
	let call_size = sizes.size( "call" , 6 * MB , 10 * KB , 10 * MB );
	let batch_size = sizes.number( "batch" , 500 , 1 , 10_000 );
	// `room::Part` has no room for three larger ones at once.
	let piece_size = sizes.size( "piece" , 8 * MB , MB , 8 * MB );
	let note_size = sizes.size( "note" , 64 * KB , KB , MB );
	if doc_size > call_size {
		// The line of whichever of the two is in the file.
		reader.add( Problem {
			line: sizes.line( "doc" ).max( sizes.line( "call" ) ) ,
			message: "sizes.doc must not be larger than sizes.call, or the largest docs could \
                           never be sent"
				.to_owned() ,
		});
	}
	sizes.finish();

	let jobs = top.child( "jobs" );
	let longest_job = jobs.duration( "longest" , DAY , MINUTE , 7 * DAY );
	jobs.finish();
	let logs = top.child( "logs" );
	let log_limits = LogLimits {
		a_day: logs.size( "a_day" , 10 * MB , 100 * KB , 10 * GB ) ,
		all: logs.size( "all" , GB , MB , 1000 * GB ) ,
	};
	logs.finish();
	let locks = top.child( "locks" );
	let locks_last = locks.duration( "last" , 30 * SECOND , SECOND , HOUR );
	locks.finish();
	let always_on = top.child( "always" );
	let always = crate::always::Settings {
		most: usize::try_from( always_on.number( "most" , 5 , 0 , 100 ) ).unwrap_or( 5 ) ,
		memory: always_on.size( "memory" , 1536 * MB , 0 , 1000 * GB ) ,
		quiet: always_on.duration( "quiet" , MINUTE , 10 * SECOND , HOUR ) ,
	};
	always_on.finish();
	let keeping = top.child( "keeping" );
	let retry_keys = keeping.duration( "retry_keys" , DAY , MINUTE , 30 * DAY );
	let uploads = keeping.duration( "uploads" , DAY , HOUR , 30 * DAY );
	let exports = keeping.duration( "exports" , DAY , HOUR , 30 * DAY );
	let removed = keeping.duration( "removed" , 30 * DAY , Duration::ZERO , 10_000 * DAY );
	let usage = keeping.duration( "usage" , 365 * DAY , 90 * DAY , 10_000 * DAY );
	let reports = keeping.duration( "reports" , 30 * DAY , Duration::ZERO , 10_000 * DAY );
	keeping.finish();
	let asking = top.child( "asking" );
	let asks_a_day = asking.number( "a_day" , 10 , 1 , 1000 );
	let asks_a_day = usize::try_from( asks_a_day ).unwrap_or( usize::MAX );
	asking.finish();
	let backups = read_backups( &top.child( "backups" ) );
	let restore_test = read_restore_test( &top.child( "restore_test" ) );
	let updating = read_updating( &top.child( "updating" ) );
	let alerts = read_alerts( &top.child( "alerts" ) );
	let notifications = read_notifications( &top.child( "notifications" ) );
	let services = services::read_services( &top.child( "services" ) );
	let sites = read_sites( &top.child( "sites" ) , port );
	sandboxes.service_hosts =
		services.iter().map( |( name , one )| ( name.clone() , one.hosts.clone() ) ).collect();

	let disk = top.size( "disk" , 20 * GB , 10 * MB , 100_000 * GB );
	let images = top.size( "images" , 8 * GB , 10 * MB , 100_000 * GB );

	let docker_section = top.child( "docker" );
	let docker = read_docker( &docker_section );
	let tests = top.child( "tests" );
	let test_machine = tests.text( "machine" , "" );
	if !is_ssh_name( &test_machine ) {
		tests.wrong( "machine" , &format!( "must be a name for ssh, not {test_machine:?}" ) );
	}
	tests.finish();
	let data_dir = LAYOUT.data_dir.map_or_else( || join( root , &docker.data_dir ) , PathBuf::from );
	top.finish();

	let settings = Settings {
		file: file.to_owned() ,
		// Nobody could make it beside the settings of a packed app.
		secret_file: if pack.is_some() { &data_dir } else { config_dir }.join( "secret.key" ) ,
		control_dir: LAYOUT.control_dir.map_or_else( || data_dir.join( "control" ) , PathBuf::from ) ,
		data_dir ,
		address ,
		https ,
		listen_host: LAYOUT.listen_host.into() ,
		port ,
		trusted_proxies ,
		repos ,
		services ,
		sign_in_tries ,
		link_lasts ,
		api_keys ,
		signing_in: ways ,
		level ,
		invite_lasts ,
		links ,
		messages ,
		doc_size ,
		call_size ,
		batch_size ,
		piece_size ,
		note_size ,
		longest_job ,
		disk ,
		images ,
		sandboxes ,
		builds ,
		people: people_limits ,
		logs: log_limits ,
		locks_last ,
		always ,
		retry_keys ,
		asks_a_day ,
		usage ,
		reports ,
		uploads ,
		exports ,
		removed ,
		backups ,
		restore_test ,
		updating ,
		alerts ,
		notifications ,
		sites ,
		docker ,
		test_machine ,
		pack ,
	};
	let ( warnings , mut problems ) = reader.finish();
	if broken {
		problems.truncate( 1 );
	}
	Parsed { settings , warnings , problems }
}

fn read_restore_test( section: &Section ) -> RestoreTest {
	let machine = section.text( "machine" , "" );
	if !is_ssh_name( &machine ) {
		section.wrong( "machine" , &format!( "must be a name for ssh, not {machine:?}" ) );
	}
	let every = section.duration( "every" , 7 * DAY , HOUR , 365 * DAY );
	let keep = section.number( "keep" , 4 , 1 , 1000 );
	let longest = section.duration( "longest" , 4 * HOUR , MINUTE , 30 * DAY );
	section.finish();
	RestoreTest { machine , every , keep , longest }
}

fn read_sites( section: &Section , host: u16 ) -> Sites {
	let port = section.number( "port" , 7364 , 1 , 65535 );
	let port = u16::try_from( port ).unwrap_or_default();
	if port == host {
		section.wrong( "port" , "must be another one than the port of the host" );
	}
	let memory = section.size( "memory" , 128 * MB , 32 * MB , 100 * GB );
	let cpus = section.text( "cpus" , "0.5" );
	if !cpus.parse::<f64>().is_ok_and( |cpus| ( 0.1..=1024.0 ).contains( &cpus ) ) {
		section.wrong( "cpus" , &format!( "must be a number from 0.1 to 1024, not {cpus:?}" ) );
	}
	let speed = section.size( "speed" , 5 * MB , 10_000 , 10 * GB );
	let requests = section.number( "requests" , 300 , 10 , 1_000_000 );
	let kept = crate::sites::Settings {
		size: section.size( "size" , 2 * GB , MB , 10_000 * GB ) ,
		versions: section.number( "versions" , 5 , 1 , 1000 ) ,
		keep: section.duration( "keep" , 30 * DAY , Duration::ZERO , 3650 * DAY ) ,
	};
	section.finish();
	Sites { port , memory , cpus , speed , requests , kept }
}

fn read_updating( section: &Section ) -> Updating {
	let updating = Updating {
		private_jobs: section.duration( "private_jobs" , 10 * MINUTE , Duration::ZERO , 6 * HOUR ) ,
		calls: section.duration( "calls" , 100 * SECOND , Duration::ZERO , HOUR ) ,
		jobs: section.duration( "jobs" , 30 * SECOND , Duration::ZERO , 10 * MINUTE ) ,
		check: section.duration( "check" , MINUTE , 5 * SECOND , HOUR ) ,
		free: section.size( "free" , 5 * GB , 0 , 1000 * GB ) ,
	};
	section.finish();
	updating
}

const PUSHOVER: &str = "https://api.pushover.net/1/messages.json";

fn read_alerts( section: &Section ) -> Alerts {
	let watched_by = section.text( "watched_by" , "" );
	if !is_ssh_name( &watched_by ) {
		section.wrong( "watched_by" , &format!( "must be a name for ssh, not {watched_by:?}" ) );
	}
	let to = read_senders( &section.child( "to" ) , true );
	section.finish();
	Alerts { to , watched_by }
}

/// Reads Pushover and iPB, with the key of one person if they are for one.
fn read_senders( senders: &Section , has_user: bool ) -> Vec<Sender> {
	let mut to = Vec::new();
	for ( kind , _ ) in senders.keys() {
		let one = senders.child( kind );
		let given = one.text( "address" , "" );
		let address = match kind {
			"pushover" if given.is_empty() => Some( PUSHOVER.to_owned() ) ,
			"ipb" => clean_address( &given ).map( |address| format!( "{address}/api/v1/messages" ) ) ,
			"pushover" => {
				one.wrong( "address" , "cannot be changed" );
				None
			}
			_ => {
				senders.wrong( kind , "is not a sender. There are pushover and ipb" );
				continue;
			}
		};
		if address.is_none() && kind == "ipb" {
			one.wrong( "address" , "must be the address of iPB, such as https://push.example.com" );
		}
		let secret = |name: &str| {
			let value = one.text( name , "" );
			let good = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains( &byte );
			// What is wrong with it must not say what it is.
			if value.is_empty() || !value.bytes().all( good ) {
				one.wrong( name , &format!( "must be the {name} that {kind} gave you" ) );
			}
			Hidden::new( value )
		};
		let token = secret( "token" );
		let user = if has_user { secret( "user" ) } else { Hidden::new( String::new() ) };
		one.finish();
		to.extend( address.map( |address| Sender { kind: kind.to_owned() , address , token , user } ) );
	}
	senders.finish();
	to
}

fn read_notifications( section: &Section ) -> Notifications {
	let devices = section.flag( "devices" , true );
	let senders = read_senders( &section.child( "senders" ) , false );
	let keep = section.duration( "keep" , 30 * DAY , DAY , 3650 * DAY );
	let try_for = section.duration( "try_for" , DAY , MINUTE , 28 * DAY );
	let from_one_app = section.number( "from_one_app" , 60 , 1 , 100_000 );
	section.finish();
	Notifications { devices , senders , keep , try_for , from_one_app }
}

/// Whether ssh can get it. It would take one that starts with - for an option.
fn is_ssh_name( name: &str ) -> bool {
	let good = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.@".contains( &byte );
	!name.starts_with( '-' ) && name.bytes().all( good )
}

fn read_backups( section: &Section ) -> Backups {
	let to = section.text( "to" , "" );
	// It goes to rclone, which would take one that starts with - for an option.
	if to.starts_with( '-' ) || to.chars().any( char::is_control ) {
		section.wrong( "to" , "must be a place that rclone knows, such as gdrive:HostBackups" );
	}
	let at = section.text( "at" , "02:00" );
	let at = Time::strptime( "%H:%M" , &at ).unwrap_or_else( |_| {
		section.wrong( "at" , &format!( "must be a time such as \"02:00\", not {at:?}" ) );
		Time::midnight()
	});
	let keep = section.child( "keep" );
	let kept = KeepBackups {
		daily: keep.number( "daily" , 7 , 1 , 1000 ) ,
		weekly: keep.number( "weekly" , 4 , 0 , 1000 ) ,
		monthly: keep.number( "monthly" , 12 , 0 , 1000 ) ,
	};
	keep.finish();
	let late_after = section.duration( "late_after" , 26 * HOUR , HOUR , 365 * DAY );
	section.finish();
	Backups { to , at , keep: kept , late_after }
}

/// Reads the host's one address. It is compared with the Origin that a browser
/// sends, so it has to be written exactly as a browser does.
fn read_address( top: &Section ) -> ( String , bool ) {
	let given = top.text( "address" , "" );
	let address = clean_address( &given ).unwrap_or_else( || {
		top.wrong(
			"address" ,
			"must be the host's own address, such as https://lambda.example.com, with nothing \
                after the name. Only http://localhost and http://127.0.0.1, for development, can \
                start with http:// and have a port" ,
		);
		given
	});
	let https = address.starts_with( "https://" );
	( address , https )
}

/// Writes an address as a browser does. There is none for what cannot be one.
#[ must_use ]
pub fn clean_address( given: &str ) -> Option<String> {
	let address = given.to_lowercase();
	let good = match address.strip_prefix( "https://" ) {
		Some( name ) => is_host_name( name ) ,
		None => is_local( &address ) ,
	};
	// A browser leaves out port 80 in the Origin.
	good.then( || address.strip_suffix( ":80" ).unwrap_or( &address ).to_owned() )
}

/// Whether it is a domain name with at least one dot, and not an IP address.
pub( crate ) fn is_host_name( name: &str ) -> bool {
	let good_label = |label: &str| {
		( 1..=63 ).contains( &label.len() )
			&& !label.starts_with( '-' )
			&& !label.ends_with( '-' )
			&& label.bytes().all( |byte| matches!( byte , b'a'..=b'z' | b'0'..=b'9' | b'-' ) )
	};
	let last = name.rsplit( '.' ).next().unwrap_or_default();
	name.len() <= 253
		&& name.contains( '.' )
		&& name.split( '.' ).all( good_label )
		&& last.starts_with( |letter: char| letter.is_ascii_lowercase() )
}

fn is_local( address: &str ) -> bool {
	let Some( rest ) = address
		.strip_prefix( "http://localhost" )
		.or_else( || address.strip_prefix( "http://127.0.0.1" ) )
	else {
		return false;
	};
	let Some( port ) = rest.strip_prefix( ':' ) else { return rest.is_empty() };
	!port.starts_with( [ '0' , '+' ] ) && port.parse::<u16>().is_ok()
}

/// Leaves out a `.` in between, so that messages show the path as people write it.
fn join( root: &Path , path: &str ) -> PathBuf {
	root.join( path ).components().collect()
}

fn read_networks( section: &Section , key: &str , fallback: &[ &str ] ) -> Vec<Network> {
	let mut networks = Vec::new();
	for written in section.texts( key , fallback ) {
		match written.parse() {
			Ok( network ) => networks.push( network ) ,
			Err( _ ) => section.wrong(
				key ,
				&format!(
					"must hold IP addresses or ranges such as 172.31.27.0/24, not {written:?}"
				) ,
			) ,
		}
	}
	networks
}

fn read_repos( repos: &Section , root: &Path ) -> Vec<Repo> {
	let mut result = Vec::new();
	for ( name , line ) in repos.keys() {
		let repo = repos.child( name );
		let wrong = |message: String| repos.reader().add( Problem { line , message } );
		if !is_plain( name ) {
			wrong( format!(
				"repos.{name}: a repo's name has only lowercase letters, digits, - and _"
			));
		}
		let ( folder , address ) = ( repo.text( "folder" , "" ) , repo.text( "address" , "" ) );
		let hidden = |key| repo.has( key ).then( || Hidden::new( repo.text( key , "" ) ) );
		let ( token , webhook_secret ) = ( hidden( "token" ) , hidden( "webhook_secret" ) );
		let source = match ( folder.is_empty() , address.is_empty() ) {
			( false , true ) => {
				for key in [ "token" , "webhook_secret" ].into_iter().filter( |key| repo.has( key ) ) {
					repo.wrong( key , "is only for a repo with an address" );
				}
				Source::Folder( join( root , &folder ) )
			}
			( true , false ) => {
				if !is_repo_address( &address ) {
					repo.wrong(
						"address" ,
						"must start with https:// and have no name, password or spaces in it" ,
					);
				}
				if token.as_ref().is_some_and( |token| !is_token( token.reveal() ) ) {
					repo.wrong( "token" , "has a sign that no token has" );
				}
				if webhook_secret.as_ref().is_some_and( |secret| secret.reveal().len() < 16 ) {
					repo.wrong( "webhook_secret" , "must have at least 16 signs" );
				}
				Source::Git { address , token }
			}
			_ => {
				wrong( format!( "repos.{name} needs either an address or a folder" ) );
				continue;
			}
		};
		let is_folder = matches!( source , Source::Folder( _ ) );
		let usual = if is_folder { SECOND } else { MINUTE };
		let check_every = repo.duration( "check_every" , usual , SECOND , DAY );
		repo.finish();
		result.push( Repo { name: name.to_owned() , source , check_every , webhook_secret } );
	}
	result
}

/// Whether a repo can be got from there, and nothing in it is private.
#[ must_use ]
pub fn is_repo_address( address: &str ) -> bool {
	if cfg!( test ) && address.starts_with( "file://" ) {
		return true;
	}
	let Some( rest ) = address.strip_prefix( "https://" ) else { return false };
	let ( host , path ) = rest.split_once( '/' ).unwrap_or( ( rest , "" ) );
	let bad =
		|sign: char| sign.is_whitespace() || sign.is_control() || matches!( sign , '@' | '?' | '#' );
	!host.is_empty() && !path.is_empty() && !rest.contains( bad )
}

/// Whether it can go into a header.
#[ must_use ]
pub fn is_token( token: &str ) -> bool {
	!token.is_empty() && token.bytes().all( |byte| byte.is_ascii_graphic() )
}

fn read_slow( section: &Section ) -> Slow {
	// The host remembers the last 200 calls of a lambda.
	let calls = usize::try_from( section.number( "calls" , 100 , 1 , 200 ) ).unwrap_or( 100 );
	let time =
		section.duration( "time" , Duration::from_millis( 300 ) , Duration::from_millis( 1 ) , HOUR );
	section.finish();
	Slow { calls , time }
}

/// By their names in the settings. The last one is only for a packed app.
pub( super ) const RUNNERS: [ ( &str , RunnerKind ); 3 ] = [
	( "firecracker" , RunnerKind::Firecracker ) ,
	( "process" , RunnerKind::Process ) ,
	( "processes" , RunnerKind::Processes ) ,
];

fn read_sandboxes( section: &Section , kinds: &[ ( &str , RunnerKind ) ] , slow: Slow ) -> Sandboxes {
	let named = section.text( "runner" , "firecracker" );
	let found = kinds.iter().find( |( name , _ )| *name == named );
	let runner = found.map_or( RunnerKind::Firecracker , |( _ , kind )| *kind );
	if found.is_none() {
		let names: Vec<_> = kinds.iter().map( |( name , _ )| *name ).collect();
		section.wrong( "runner" , &format!( "must be {}, not {named:?}" , names.join( " or " ) ) );
	}
	let ( one , ready ) = ( section.child( "one" ) , section.child( "ready" ) );
	let nested = section.child( "nested" );
	let memory = section.size( "memory" , 8 * GB , 256 * MB , 1000 * GB );
	let most = usize::try_from( ready.number( "most" , 5 , 1 , 100 ) ).unwrap_or( 5 );
	let private_addresses = read_networks( section , "private_addresses" , &[] );
	let own_address = section.text( "own_address" , OWN_ADDRESS );
	if ![ "https://" , "http://127.0.0.1:" ].iter().any( |start| own_address.starts_with( start ) ) {
		section.wrong( "own_address" , &format!( "must start with https://, not {own_address:?}" ) );
	}
	let sandboxes = Sandboxes {
		runner ,
		memory ,
		nested_memory: nested.size( "memory" , memory / 8 * 3 , 0 , 1000 * GB ) ,
		depth: usize::try_from( nested.number( "depth" , 5 , 1 , 20 ) ).unwrap_or( 5 ) ,
		cpu: section.number( "cpu" , 4 , 1 , 1024 ) ,
		one_memory: one.size( "memory" , 256 * MB , 128 * MB , 1000 * GB ) ,
		one_cpu: u8::try_from( one.number( "cpu" , 1 , 1 , 32 ) ).unwrap_or( 1 ) ,
		wasm_memory: 64 * MB ,
		ready_for: ready.duration( "for" , 10 * MINUTE , SECOND , DAY ) ,
		ready_longest: ready.duration( "longest" , HOUR , SECOND , DAY ) ,
		ready_most: most ,
		used_for: section.duration( "used_for" , 5 * MINUTE , SECOND , DAY ) ,
		private_addresses ,
		own_address ,
		service_hosts: BTreeMap::new() ,
		slow ,
	};
	one.finish();
	ready.finish();
	nested.finish();
	let rest = memory.saturating_sub( sandboxes.nested_memory );
	if sandboxes.one_memory > rest || u64::from( sandboxes.one_cpu ) > sandboxes.cpu {
		section.wrong(
			"one" ,
			"must fit into what all sandboxes get together, without the nested part" ,
		);
	}
	section.finish();
	sandboxes
}

fn read_builds( section: &Section ) -> Builds {
	let usual = || BUILD_HOSTS.iter().map( |&host| ( host.to_owned() , 0 ) ).collect();
	let mut hosts = Hosts::default();
	for ( written , line ) in section.list( "hosts" ).unwrap_or_else( usual ) {
		if let Err( wrong ) = hosts.add( &written ) {
			let message = format!( "builds.hosts: {written:?} {wrong}" );
			section.reader().add( Problem { line , message } );
		}
	}
	let builds = Builds {
		hosts ,
		time: section.duration( "time" , 10 * MINUTE , 10 * SECOND , DAY ) ,
		download: section.size( "download" , 2 * GB , MB , 1000 * GB ) ,
		disk: section.size( "disk" , 4 * GB , 100 * MB , 1000 * GB ) ,
		every: section.duration( "every" , 30 * DAY , DAY , 3650 * DAY ) ,
	};
	section.finish();
	builds
}

fn read_docker( docker: &Section ) -> Docker {
	let bind_address = docker.text( "bind_address" , "127.0.0.1" );
	if bind_address.parse::<IpAddr>().is_err() {
		docker.wrong( "bind_address" , &format!( "must be an IP address, not {bind_address:?}" ) );
	}
	let network = docker.text( "network" , "projectlambda-net" );
	if !is_plain( &network ) {
		let help = format!( "has only lowercase letters, digits, - and _, not {network:?}" );
		docker.wrong( "network" , &help );
	}
	let subnet = docker.text( "subnet" , "172.31.27.0/24" );
	let gateway = docker.text( "gateway" , "172.31.27.1" );
	match subnet.parse::<Network>() {
		Ok( range ) if subnet.contains( '/' ) && range.is_start() => {
			if !gateway.parse().is_ok_and( |address| range.contains( address ) ) {
				let help = format!( "must be an address inside {subnet}, not {gateway:?}" );
				docker.wrong( "gateway" , &help );
			}
		}
		_ => {
			let help =
				format!( "must be a range of addresses such as 172.31.27.0/24, not {subnet:?}" );
			docker.wrong( "subnet" , &help );
		}
	}
	let memory = docker.size( "memory" , GB , 64 * MB , 1000 * GB );
	let cpus = docker.text( "cpus" , "1" );
	if !cpus.parse::<f64>().is_ok_and( |cpus| ( 0.1..=1024.0 ).contains( &cpus ) ) {
		docker.wrong( "cpus" , &format!( "must be a number from 0.1 to 1024, not {cpus:?}" ) );
	}
	let pids = docker.number( "pids" , 4096 , 16 , 100_000 );
	let data_dir = docker.text( "data_dir" , "./data" );
	docker.finish();
	Docker { bind_address , network , subnet , gateway , memory , cpus , pids , data_dir }
}
