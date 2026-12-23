//! Which addresses are on the public internet. Whatever is not known to be is private.

use std::net::{ IpAddr , Ipv4Addr , Ipv6Addr };

/// Ranges of IPv4 that are not public, with how many bits of each are fixed: this network,
/// private ones, shared ones, this machine, link-local, special ones, examples, old relays, tests
/// of speed, and from 224 on multicast and reserved ones.
const NOT_PUBLIC_V4: [ ( Ipv4Addr , u32 ); 15 ] = [
	( Ipv4Addr::new( 0 , 0 , 0 , 0 ) , 8 ) ,
	( Ipv4Addr::new( 10 , 0 , 0 , 0 ) , 8 ) ,
	( Ipv4Addr::new( 100 , 64 , 0 , 0 ) , 10 ) ,
	( Ipv4Addr::new( 127 , 0 , 0 , 0 ) , 8 ) ,
	( Ipv4Addr::new( 169 , 254 , 0 , 0 ) , 16 ) ,
	( Ipv4Addr::new( 172 , 16 , 0 , 0 ) , 12 ) ,
	( Ipv4Addr::new( 192 , 0 , 0 , 0 ) , 24 ) ,
	( Ipv4Addr::new( 192 , 0 , 2 , 0 ) , 24 ) ,
	( Ipv4Addr::new( 192 , 88 , 99 , 0 ) , 24 ) ,
	( Ipv4Addr::new( 192 , 168 , 0 , 0 ) , 16 ) ,
	( Ipv4Addr::new( 198 , 18 , 0 , 0 ) , 15 ) ,
	( Ipv4Addr::new( 198 , 51 , 100 , 0 ) , 24 ) ,
	( Ipv4Addr::new( 203 , 0 , 113 , 0 ) , 24 ) ,
	( Ipv4Addr::new( 224 , 0 , 0 , 0 ) , 4 ) ,
	( Ipv4Addr::new( 240 , 0 , 0 , 0 ) , 4 ) ,
];

/// The only part of IPv6 that is public, and what in it is not: special ones with Teredo,
/// examples, 6to4, and more examples. Teredo and 6to4 have an IPv4 address inside.
const PUBLIC_V6: ( Ipv6Addr , u32 ) = ( Ipv6Addr::new( 0x2000 , 0 , 0 , 0 , 0 , 0 , 0 , 0 ) , 3 );
const NOT_PUBLIC_V6: [ ( Ipv6Addr , u32 ); 4 ] = [
	( Ipv6Addr::new( 0x2001 , 0 , 0 , 0 , 0 , 0 , 0 , 0 ) , 23 ) ,
	( Ipv6Addr::new( 0x2001 , 0xdb8 , 0 , 0 , 0 , 0 , 0 , 0 ) , 32 ) ,
	( Ipv6Addr::new( 0x2002 , 0 , 0 , 0 , 0 , 0 , 0 , 0 ) , 16 ) ,
	( Ipv6Addr::new( 0x3fff , 0 , 0 , 0 , 0 , 0 , 0 , 0 ) , 20 ) ,
];

/// Whether an address is public. An IPv4 address that is written as IPv6 is looked at as what it
/// is.
pub fn is_public( address: IpAddr ) -> bool {
	match address.to_canonical() {
		IpAddr::V4( address ) => {
			let is_in = |( start , fixed ): ( Ipv4Addr , u32 )| {
				( u32::from( address ) ^ u32::from( start ) ) >> ( 32 - fixed ) == 0
			};
			!NOT_PUBLIC_V4.into_iter().any( is_in )
		}
		IpAddr::V6( address ) => {
			let is_in = |( start , fixed ): ( Ipv6Addr , u32 )| {
				( u128::from( address ) ^ u128::from( start ) ) >> ( 128 - fixed ) == 0
			};
			is_in( PUBLIC_V6 ) && !NOT_PUBLIC_V6.into_iter().any( is_in )
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn public_and_private() {
		for public in [
			"1.1.1.1" ,
			"9.255.255.255" ,
			"11.0.0.0" ,
			"93.184.216.34" ,
			"100.63.255.255" ,
			"100.128.0.0" ,
			"126.255.255.255" ,
			"128.0.0.1" ,
			"172.15.255.255" ,
			"172.32.0.0" ,
			"192.167.255.255" ,
			"198.17.255.255" ,
			"198.20.0.0" ,
			"223.255.255.255" ,
			"2606:4700::1111" ,
			"2a00:1450::1" ,
			"::ffff:1.1.1.1" ,
		] {
			assert!( is_public( public.parse().unwrap() ) , "{public}" );
		}
		for private in [
			"0.0.0.0" ,
			"0.1.2.3" ,
			"10.0.0.1" ,
			"100.64.0.1" ,
			"100.127.255.255" ,
			"127.0.0.1" ,
			"127.255.0.1" ,
			"169.254.169.254" ,
			"172.16.0.1" ,
			"172.31.27.1" ,
			"192.0.0.1" ,
			"192.0.2.1" ,
			"192.88.99.1" ,
			"192.168.1.1" ,
			"198.18.0.1" ,
			"198.19.255.255" ,
			"198.51.100.1" ,
			"203.0.113.1" ,
			"224.0.0.1" ,
			"239.255.255.255" ,
			"240.0.0.1" ,
			"255.255.255.255" ,
			"::" ,
			"::1" ,
			"::ffff:127.0.0.1" ,
			"::ffff:192.168.1.1" ,
			"::ffff:7f00:1" ,
			"::127.0.0.1" ,
			"64:ff9b::7f00:1" ,
			"64:ff9b:1::1" ,
			"100::1" ,
			"2001::1" ,
			"2001:db8::1" ,
			"2002:7f00:1::" ,
			"3fff::1" ,
			"5f00::1" ,
			"fc00::1" ,
			"fd12:3456::1" ,
			"fe80::1" ,
			"fec0::1" ,
			"ff02::1" ,
		] {
			assert!( !is_public( private.parse().unwrap() ) , "{private}" );
		}
	}
}
