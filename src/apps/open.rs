//! What the shell asks for: the apps of the home screen, and what it needs to show
//! one page.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::{ App , Apps , paths };
use crate::backup::{ FromBackup , restored };
use crate::collections::Collection;
use crate::docs::paths::Path;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keys::Ending;
use crate::people::{ Instance , Member };
use crate::pieces::{ Piece , PieceKind };
use crate::wire::{ Access , Call , Failure , Input , Kind , Reach , Registry , Site , Verb };

/// The one answer for every address that leads nowhere and every app that the person
/// may not open, so that neither says whether there is such an app.
pub( super ) fn nowhere() -> Failure {
	Failure::not_found( "There is nothing here that you can open." )
}

fn word( access: Access ) -> Json {
	if access == Access::Write { "write" } else { "read" }.into()
}

/// What the shell has to know of the collections that a page lists, to open and seal their
/// docs. One that is not there is left out.
fn collections_of(
	collections: &BTreeMap<String , Access> ,
	instance: &Instance ,
	account: Uuid ,
) -> Result<Json> {
	let shown = instance.database.view( |tx| {
		let mut shown = Vec::new();
		for ( name , access ) in collections {
			let Some( found ) = instance.collections.find( name ) else { continue };
			let state = Collection::state( tx , found.id )?;
			let mode = state.modes.get( &account ).map( |mode| mode.to_json( account ) );
			let paths = |fields: &[ Path ]| -> Json {
				fields.iter().map( ToString::to_string ).collect::<Vec<_>>().into()
			};
			shown.push( Json::object( [
				( "name" , name.as_str().into() ) ,
				( "id" , found.id.into() ) ,
				( "access" , word( *access ) ) ,
				( "new_docs" , found.encryption.as_str().into() ) ,
				( "has_sealed" , state.has_sealed.into() ) ,
				( "mode" , mode.into() ) ,
				( "filter" , paths( &found.indexes.filter ) ) ,
				( "text" , paths( &found.indexes.text ) ) ,
				( "delete_after" , found.keep.delete_after.map( |time| time.as_secs() ).into() ) ,
				( "is_throwaway" , found.keep.is_throwaway.into() ) ,
				( "name_field" , found.keep.name_field.as_ref().map( ToString::to_string ).into() ) ,
			] ) );
		}
		Ok( shown )
	} )?;
	Ok( Json::List( shown ) )
}

impl Apps {
	/// What the shell has to know of the lambdas that a page lists, to let them open docs.
	/// One that is not there is left out.
	fn lambdas_of( &self , page: &Piece , instance: &Instance ) -> Json {
		let pieces = self.pieces();
		let found = page
			.lambdas
			.iter()
			.filter_map( |name| Some( ( name , pieces.find( name , PieceKind::Lambda ).ok()? ) ) );
		let shown = found.map( |( name , lambda )| {
			let collections = lambda.collections.iter();
			let collections = collections.map( |( name , access )| ( name.clone() , word( *access ) ) );
			let sign = instance.keys.lambda( lambda.id ).public();
			Json::object( [
				// As the page lists it, which can be a name from before a rename.
				( "name" , name.as_str().into() ) ,
				( "sign" , URL_SAFE_NO_PAD.encode( sign.as_bytes() ).into() ) ,
				( "collections" , Json::Object( collections.collect() ) ) ,
			] )
		} );
		Json::List( shown.collect() )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Do = fn( &Apps , &mut Call , &Input ) -> Result<Json>;
		let verbs: [ ( &str , bool , Do ); 4 ] = [
			( "apps.list" , false , |apps , call , _| apps.home( call ) ) ,
			( "session.new_app_link" , true , Self::new_app_link ) ,
			( "session.new_pass" , true , Self::new_pass ) ,
			( "session.open_page" , false , Self::open_page ) ,
		];
		for ( name , changes , run ) in verbs {
			let apps = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &apps , call , input ) );
		}
	}

	/// Decides whether a person may open an app in one instance, and gives their
	/// account there. Everything asks here, and nowhere else.
	pub( super ) fn may_open(
		&self ,
		person: Uuid ,
		app: &App ,
		instance: Uuid ,
	) -> Result<Option<Member>> {
		if !app.instances.contains( &instance ) {
			return Ok( None );
		}
		self.people.member( person , instance )
	}

	/// Whether there is an instance in which a person may open an app.
	pub( super ) fn may_open_any( &self , person: Uuid , app: &App ) -> Result<bool> {
		for instance in &app.instances {
			if self.may_open( person , app , *instance )?.is_some() {
				return Ok( true );
			}
		}
		Ok( false )
	}

	fn home( &self , call: &Call ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let mut shown = Vec::new();
		for app in self.list() {
			if app.listed && self.may_open_any( person , &app )? {
				shown.push( app );
			}
		}
		shown.sort_by_key( |app| app.name.to_lowercase() );
		let mut items = Vec::new();
		for app in shown {
			let mut item = vec![
				( "name" , app.name.as_str().into() ) ,
				( "slug" , app.slug.as_str().into() ) ,
				( "icon" , app.icon.clone().into() ) ,
				( "color" , app.color.clone().into() ) ,
				( "description" , app.description.clone().into() ) ,
			];
			item.extend( self.way_in( person , &app )? );
			items.push( Json::object( item ) );
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Finds the page of an address and gives a key for it.
	fn open_page( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let path = input.text( "path" )?;
		let time_zone = input.optional_text( "time_zone" )?;

		let ( app , address ) = if let Some( id ) = call.site.app {
			( self.by_id( id ) , paths::read_at_app( path ).ok_or_else( nowhere )? )
		} else {
			let ( slug , address ) = paths::read( path ).ok_or_else( nowhere )?;
			( self.find( slug ) , address )
		};
		let app = app.ok_or_else( nowhere )?;
		let instance = self.instance_of( &app , address.instance )?;
		let member = self.may_open( signed_in.person , &app , instance.id )?.ok_or_else( nowhere )?;
		let ( path , page , view ) = paths::find( &app.pages , address.rest ).ok_or_else( nowhere )?;
		let page = self.pieces().by_id( *page ).ok_or_else( nowhere )?;
		if call.site.app.is_none()
			&& let Some( own ) = &app.address
		{
			// The path means the same there, without the slug.
			let rest = input.text( "path" )?.strip_prefix( &format!( "/{}" , app.slug ) );
			let rest = rest.filter( |rest| !rest.is_empty() ).unwrap_or( "/" );
			return Ok( Json::object( [ ( "address" , format!( "{own}{rest}" ).into() ) ] ) );
		}

		let time_zone = match time_zone {
			Some( name ) => self.people.save_time_zone( signed_in.person , name )? ,
			None => None ,
		};
		let member = Member { time_zone: time_zone.unwrap_or( member.time_zone ) , ..member };
		let reach = Reach {
			instance: instance.id ,
			account: member.id ,
			app: app.id ,
			collections: page.collections.clone() ,
			lambdas: page.lambdas.clone() ,
			piece: page.id ,
			name: page.name.clone() ,
			repo: page.repo.clone() ,
			trial: None ,
			secrets: BTreeSet::new() ,
			run: None ,
			is_keyed: false ,
			keyed: None ,
			ending: Ending::default() ,
		};
		let account = member.id;
		let ( key , ends ) = self.people.new_page_key( signed_in.session , reach );
		// Last, because an answer that fails takes no cookie along.
		self.people.renew( call )?;
		let mut base =
			if app.address.is_some() { String::new() } else { format!( "/{}" , app.slug ) };
		if app.instances.first() != Some( &instance.id ) {
			base += &format!( "/~{}" , instance.short_name );
		}
		let from_backup = self.people.database().view( restored )?;
		let secret = self.people.page_file_secret( signed_in.session , page.id , page.version );
		Ok( Json::object( [
			(
				"app" ,
				Json::object( [
					( "name" , app.name.as_str().into() ) ,
					( "slug" , app.slug.as_str().into() ) ,
					( "icon" , app.icon.clone().into() ) ,
				] ) ,
			) ,
			( "instance" , instance.to_json() ) ,
			( "base" , base.into() ) ,
			( "page" , path.into() ) ,
			// It stays the same after a release, unlike the address of the files.
			( "piece" , page.id.into() ) ,
			// So that the shell knows which addresses belong to another page.
			( "pages" , app.pages.keys().cloned().collect::<Vec<_>>().into() ) ,
			( "view" , view.into() ) ,
			( "files" , format!( "/_host/files/{secret}/" ).into() ) ,
			( "key" , key.into() ) ,
			( "key_ends" , ends.into() ) ,
			( "text" , Json::Object( page.texts.clone() ) ) ,
			( "me" , Json::object( member.fields() ) ) ,
			( "look" , self.people.look_of( account , Some( app.id ) )? ) ,
			( "collections" , collections_of( &page.collections , &instance , account )? ) ,
			( "repo" , page.repo.as_str().into() ) ,
			( "lambdas" , self.lambdas_of( &page , &instance ) ) ,
			// So that the shell knows why docs can be older than those that it had.
			( "restored" , from_backup.map( FromBackup::to_json ).into() ) ,
		] ) )
	}

	/// Gives a key to these collections for a screen of the shell. No page is open there.
	pub( crate ) fn open_data(
		&self ,
		call: &Call ,
		app: Uuid ,
		instance: Uuid ,
		names: &BTreeSet<String> ,
		access: Access ,
	) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let instance = self.people.instance( instance ).context( "an instance is gone" )?;
		let member = self.people.member( signed_in.person , instance.id )?.ok_or_else( nowhere )?;
		let collections: BTreeMap<_ , _> =
			names.iter().map( |name| ( name.clone() , access ) ).collect();
		let account = member.id;
		let reach = Reach {
			app ,
			collections: collections.clone() ,
			..Reach::of_host( instance.id , account )
		};
		let ( key , ends ) = self.people.new_page_key( signed_in.session , reach );
		let shown = self.by_id( app ).map( |app| {
			Json::object( [
				( "name" , app.name.as_str().into() ) ,
				( "slug" , app.slug.as_str().into() ) ,
			] )
		} );
		Ok( Json::object( [
			( "app" , shown.unwrap_or_else( || Json::object( [ ( "name" , "".into() ) ] ) ) ) ,
			( "instance" , instance.to_json() ) ,
			( "key" , key.into() ) ,
			( "key_ends" , ends.into() ) ,
			( "me" , Json::object( member.fields() ) ) ,
			( "collections" , collections_of( &collections , &instance , account )? ) ,
			( "lambdas" , Json::List( Vec::new() ) ) ,
			( "repo" , "".into() ) ,
		] ) )
	}

	/// The instance that an address names, or the first one of the app.
	fn instance_of( &self , app: &App , name: Option<&str> ) -> Result<Arc<Instance>> {
		let Some( name ) = name else {
			let first = app.instances.first().context( "an app has no instance" )?;
			return self.people.instance( *first ).context( "an instance is gone" );
		};
		let mut all = app.instances.iter().filter_map( |id| self.people.instance( *id ) );
		Ok( all.find( |instance| instance.short_name == name ).ok_or_else( nowhere )? )
	}

	/// Gives the page whose files the secret in an address opens, and the version. The session has to
	/// be alive still and for this address, and its person has to be able to open an app
	/// with the page there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn page_of_secret( &self , secret: &str , site: &Site ) -> Result<Option<( Uuid , Uuid )>> {
		let Some( [ session , page , version ] ) = self.people.read_page_file_secret( secret ) else {
			return Ok( None );
		};
		let Some( person ) = self.people.person_at( session , site )? else { return Ok( None ) };
		for app in self.list() {
			let is_here = app.site().as_ref() == site.of_app();
			let has_it = is_here && app.pages.values().any( |one| *one == page );
			if has_it && self.may_open_any( person , &app )? {
				return Ok( Some( ( page , version ) ) );
			}
		}
		Ok( None )
	}
}
