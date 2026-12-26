//! Makes the folder of a packed app, as a tar file. No doc is in it, and no secret.

use std::collections::{ BTreeMap , BTreeSet };
use std::fmt::Write as _;
use std::fs;
use std::io::{ self , Write };

use anyhow::{ Context as _ , Result , ensure };
use jiff::Timestamp;

use super::{
	ABOUT , APP , About , EXAMPLE , OfApp , OfCollection , OfImage , OfPiece , package , settings_of ,
};
use crate::apps::Apps;
use crate::backup::moment;
use crate::config::edit;
use crate::json::Json;
use crate::people::People;
use crate::pieces::Piece;
use crate::runner::{ ImageFiles , Runner };

/// One that is ready to be written.
pub struct Made {
	texts: Vec<( String , Vec<u8> )> ,
	/// The images of its lambdas.
	images: Vec<( String , ImageFiles )> ,
}

impl Made {
	/// Gathers all of an app.
	///
	/// # Errors
	///
	/// With what is missing, and those of the disk and of the runner.
	pub fn gather( people: &People , apps: &Apps , runner: &dyn Runner , slug: &str ) -> Result<Self> {
		let app =
			apps.contents( slug , None )?.with_context( || format!( "there is no app {slug}" ) )?;
		let instance = people.instance( app.instance ).context( "nobody has this app" )?;
		let ( mut texts , mut images ) = ( Vec::new() , BTreeMap::new() );
		let ( mut pieces , mut secrets ) = ( Vec::new() , BTreeMap::<_ , BTreeSet<_>>::new() );
		let mut versions = BTreeSet::new();
		for id in app.pieces {
			let piece =
				apps.pieces().by_id( id ).context( "a page or a lambda of it is not live" )?;
			for secret in &piece.secrets {
				secrets.entry( secret.clone() ).or_default().insert( piece.name.clone() );
			}
			let image = if piece.has_dockerfile {
				let image = piece.image;
				let id = image.with_context( || format!( "{} has no image yet" , piece.name ) )?;
				let read = runner
					.read_image( id )
					.with_context( || format!( "the image of {}" , piece.name ) )?;
				let env = read.env.clone();
				images.insert( id , read );
				Some( OfImage { id , env } )
			} else {
				None
			};
			if versions.insert( piece.version ) {
				let packed = fs::read( &piece.package )
					.with_context( || format!( "the files of {}" , piece.name ) )?;
				texts.push( ( package( piece.version ) , packed ) );
			}
			pieces.push( describe( people , apps , &piece , image )? );
		}
		let mut collections = Vec::new();
		for name in app.collections {
			let found = instance.collections.find( &name );
			let id = found.with_context( || format!( "there is no collection {name}" ) )?.id;
			texts.push( ( settings_of( id ) , instance.collections.text( id )?.into_bytes() ) );
			collections.push( OfCollection { id , name } );
		}
		texts.push( ( APP.to_owned() , plain( &app.text )?.into_bytes() ) );
		texts.push( ( EXAMPLE.to_owned() , example( &app.name , &secrets ).into_bytes() ) );
		let about = About {
			at: Timestamp::now() ,
			commit: crate::COMMIT.to_owned() ,
			app: OfApp { id: app.id , slug: app.slug , name: app.name } ,
			collections ,
			pieces ,
		};
		texts.push( ( ABOUT.to_owned() , serde_json::to_vec_pretty( &about )? ) );
		let images = images
			.into_iter()
			.map( |( id , image )| ( format!( "disks/image-{id}.squashfs" ) , image ) )
			.collect();
		Ok( Self { texts , images } )
	}

	/// How large the tar file is.
	#[ must_use ]
	pub fn size( &self ) -> u64 {
		let texts = self.texts.iter().map( |( _ , text )| text.len() as u64 );
		moment::tar_size( texts.chain( self.images.iter().map( |( _ , image )| image.size ) ) )
	}

	/// Writes it.
	///
	/// # Errors
	///
	/// Those of `out` and of the runner.
	pub fn write( self , out: &mut dyn Write ) -> Result<()> {
		for ( name , text ) in &self.texts {
			moment::entry( out , name , text.len() as u64 , |out| Ok( out.write_all( text )? ) )?;
		}
		for ( name , mut image ) in self.images {
			moment::entry( out , &name , image.size , |out| {
				ensure!(
					io::copy( &mut image.disk , out )? == image.size ,
					"{name} came only in part"
				);
				Ok( () )
			} )?;
		}
		moment::end( out )
	}
}

fn describe(
	people: &People ,
	apps: &Apps ,
	piece: &Piece ,
	image: Option<OfImage> ,
) -> Result<OfPiece> {
	let pieces = apps.pieces();
	let records = pieces.records( people.database() )?;
	let ( _ , record ) =
		records.into_iter().find( |( id , _ )| *id == piece.id ).context( "a piece is gone" )?;
	let version = pieces.version( people.database() , piece.id , piece.version )?;
	Ok( OfPiece {
		repo: record.repo ,
		path: record.path ,
		kind: piece.kind ,
		version: piece.version ,
		commit: piece.commit.clone() ,
		defaults: version.context( "a version is gone" )?.defaults ,
		names: pieces.names_of( piece.id ) ,
		image ,
	} )
}

/// The settings of an app without who has it and its own address. Those are of one host.
pub( super ) fn plain( text: &str ) -> Result<String> {
	let text = edit::change( text , &[ "address" ] , None )?;
	Ok( edit::change( &text , &[ "instances" ] , None )? )
}

/// The settings that whoever starts it begins with.
fn example( name: &str , secrets: &BTreeMap<String , BTreeSet<String>> ) -> String {
	let mut text = format!(
		"# The settings of this packed app: {}. It reads them when it starts.\n\
		 # Every other setting of the host works here too, but for repos.\n\
		 \n\
		 address: \"http://localhost:7363\"  # where browsers reach it: this, or one with https\n\
		 sandboxes:\n  \
		 runner: firecracker       # each lambda in a virtual machine, which needs --device /dev/kvm; \
		 processes works without it, and is weaker\n  \
		 memory: 4GB               # the most memory that all lambdas get together\n  \
		 cpu: 2                    # the most processors that they get together\n  \
		 nested: {{memory: 1GB}}     # the part of that memory only for lambdas that others call\n" ,
		// Whatever is in the name stays in its line.
		Json::from( name )
	);
	if secrets.is_empty() {
		return text;
	}
	text += "\n# Its lambdas need these. Take the # away, and fill in each value.\n# secrets:\n";
	for ( secret , lambdas ) in secrets {
		let lambdas: Vec<_> = lambdas.iter().map( String::as_str ).collect();
		// Writing into a text cannot fail.
		let _ = write!(
			text ,
			"#   {secret}:\n#     value: \"\"\n#     lambdas: [{}]\n" ,
			lambdas.join( ", " )
		);
	}
	text
}

#[ cfg( test ) ]
mod tests {
	use super::*;
	use crate::config::{ RunnerKind , load_file };

	#[ test ]
	fn an_example_works_as_it_is() {
		let folder = tempfile::TempDir::new().unwrap();
		for place in [ "config" , "pack" ] {
			fs::create_dir( folder.path().join( place ) ).unwrap();
		}
		fs::write( folder.path().join( "pack" ).join( ABOUT ) , "{}" ).unwrap();
		let lambdas = BTreeSet::from( [ "a/lambdas/pay".to_owned() , "a/lambdas/look".to_owned() ] );
		let secrets = BTreeMap::from( [ ( "bank".to_owned() , lambdas ) ] );
		let text = example( "A\nrepos: b" , &secrets );
		let file = folder.path().join( "config/config.yaml" );
		fs::write( &file , &text ).unwrap();
		let ( settings , warnings ) = load_file( &file ).unwrap();
		assert!( warnings.is_empty() , "{warnings:?}" );
		assert_eq!( settings.sandboxes.runner , RunnerKind::Firecracker );
		// What the owner makes of it.
		let text = text.replace( "\n# secrets" , "\nsecrets" ).replace( "\n#   " , "\n  " );
		let text = text.replace( "\"\"" , "abc" ).replace( "firecracker  " , "processes  " );
		fs::write( &file , format!( "{text}repos: {{b: {{folder: /b}}}}\n" ) ).unwrap();
		let ( settings , warnings ) = load_file( &file ).unwrap();
		assert_eq!( settings.sandboxes.runner , RunnerKind::Processes );
		assert!( settings.repos.is_empty() );
		assert!( warnings.len() == 1 && warnings[ 0 ].message.starts_with( "repos is not used" ) );
		let secrets = crate::people::Secrets::read( &text ).unwrap();
		assert!( secrets.has( "bank" ) );
	}

	#[ test ]
	fn settings_lose_what_is_about_one_host() {
		let text = "name: A\naddress: https://a.example.com\ninstances:\n  - home\npages:\n  - a/pages/b\n";
		assert_eq!( plain( text ).unwrap() , "name: A\npages:\n  - a/pages/b\n" );
		assert_eq!( plain( "name: A\n" ).unwrap() , "name: A\n" );
	}
}
