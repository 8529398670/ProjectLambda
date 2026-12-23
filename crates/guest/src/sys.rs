//! The calls to the kernel that have no safe form in Rust: the vsock device, the
//! loopback address, and the key of the scratch disk.
#![ allow( unsafe_code ) ]

use std::fs::File;
use std::io::{ self , Read as _ };
use std::mem::size_of;
use std::os::fd::{ AsRawFd as _ , FromRawFd as _ , OwnedFd };
use std::os::unix::net::UnixStream;
use std::ptr::from_mut;

fn check( result: libc::c_int ) -> io::Result<libc::c_int> {
	if result < 0 { Err( io::Error::last_os_error() ) } else { Ok( result ) }
}

/// Connects to a port of the runner. The result is not a Unix socket, but reads,
/// writes and shuts down like one.
pub fn connect( port: u32 ) -> io::Result<UnixStream> {
	// SAFETY: all fields of it are numbers, for which 0 is fine.
	let mut address: libc::sockaddr_vm = unsafe { std::mem::zeroed() };
	address.svm_family = libc::AF_VSOCK as libc::sa_family_t;
	address.svm_cid = libc::VMADDR_CID_HOST;
	address.svm_port = port;
	// SAFETY: it takes three numbers. The descriptor is new, and only `socket` has it.
	let socket = unsafe {
		let number =
			check( libc::socket( libc::AF_VSOCK , libc::SOCK_STREAM | libc::SOCK_CLOEXEC , 0 ) )?;
		OwnedFd::from_raw_fd( number )
	};
	// SAFETY: the address is a whole sockaddr_vm, with its size, and outlives the call.
	check( unsafe {
		let size = size_of::<libc::sockaddr_vm>() as libc::socklen_t;
		libc::connect( socket.as_raw_fd() , ( &raw const address ).cast() , size )
	} )?;
	Ok( socket.into() )
}

/// Switches on the loopback device, which gives it 127.0.0.1.
pub fn bring_up_loopback() -> io::Result<()> {
	// Any socket will do.
	let socket = std::os::unix::net::UnixDatagram::unbound()?;
	// SAFETY: all fields of it are numbers, for which 0 is fine.
	let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
	for ( to , from ) in request.ifr_name.iter_mut().zip( b"lo" ) {
		*to = *from as libc::c_char;
	}
	request.ifr_ifru.ifru_flags = ( libc::IFF_UP | libc::IFF_RUNNING ) as libc::c_short;
	// SAFETY: this request reads one whole ifreq, whose name ends with a 0.
	check( unsafe {
		libc::ioctl( socket.as_raw_fd() , libc::SIOCSIFFLAGS as _ , from_mut( &mut request ) )
	} )?;
	Ok( () )
}

const KEY_SIZE: usize = 64;

/// `struct fscrypt_add_key_arg`, with the key that follows it.
#[ repr( C ) ]
struct AddKey {
	/// 2 is for a key that the kernel names by its hash.
	kind: u32 ,
	reserved: u32 ,
	/// The kernel writes the name in the first 16 bytes.
	name: [ u8; 32 ] ,
	size: u32 ,
	key_id: u32 ,
	more: [ u32; 8 ] ,
	key: [ u8; KEY_SIZE ] ,
}

/// `struct fscrypt_policy_v2`.
#[ repr( C ) ]
struct Policy {
	version: u8 ,
	contents: u8 ,
	names: u8 ,
	flags: u8 ,
	reserved: [ u8; 4 ] ,
	key: [ u8; 16 ] ,
}

// _IOWR( 'f' , 23 , struct fscrypt_add_key_arg ) and _IOR( 'f' , 19 , struct
// fscrypt_policy_v1 ). The size in the second is that of the first version.
const ADD_KEY: libc::c_ulong = 0xC050_6617;
const SET_POLICY: libc::c_ulong = 0x800C_6613;

/// Encrypts everything that comes into an empty folder, with a new key that is
/// nowhere but in the kernel of this machine.
pub fn encrypt( folder: &File ) -> io::Result<()> {
	let mut add = AddKey {
		kind: 2 ,
		reserved: 0 ,
		name: [ 0; 32 ] ,
		size: KEY_SIZE as u32 ,
		key_id: 0 ,
		more: [ 0; 8 ] ,
		key: [ 0; KEY_SIZE ] ,
	};
	File::open( "/dev/random" )?.read_exact( &mut add.key )?;
	// SAFETY: it reads the struct and the `size` bytes after it, all of them in `add`,
	// and writes only the name.
	let added =
		check( unsafe { libc::ioctl( folder.as_raw_fd() , ADD_KEY as _ , from_mut( &mut add ) ) } );
	add.key = std::hint::black_box( [ 0; KEY_SIZE ] );
	added?;
	let mut policy = Policy {
		version: 2 ,
		// AES-256-XTS for contents and AES-256-CTS for names, padded to 32 bytes.
		contents: 1 ,
		names: 4 ,
		flags: 3 ,
		reserved: [ 0; 4 ] ,
		key: [ 0; 16 ] ,
	};
	policy.key.copy_from_slice( &add.name[ ..16 ] );
	// SAFETY: it reads one whole policy of the version in its first byte.
	check( unsafe { libc::ioctl( folder.as_raw_fd() , SET_POLICY as _ , from_mut( &mut policy ) ) } )?;
	Ok( () )
}

const _: () = assert!( size_of::<AddKey>() == 80 + KEY_SIZE && size_of::<Policy>() == 24 );
