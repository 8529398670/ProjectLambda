//! What the shell asks for: the apps of the home screen, and what it needs to show
//! one page.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::{ App , Apps , Client , Reached , paths };
use crate::backup::{ FromBackup , restored };
use crate::clients::is_from;
use crate::collections::{ Collection , Encryption , Offline };
use crate::docs::may_add;
use crate::docs::paths::Path;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keys::Ending;
use crate::lists::text::Can;
use crate::lists::{ self , Sight };
use crate::people::{ Instance , Member , Rank as Role };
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
pub( super ) fn collections_of(
	collections: &BTreeMap<String , Access> ,
	instance: &Instance ,
	( account , role ): ( Uuid , Role ) ,
	offline: Offline ,
) -> Result<Json> {
	let offline = offline.min( instance.offline().mode );
	let shown = instance.database.view( |tx| {
		let mut shown = Vec::new();
		for ( name , access ) in collections {
			let Some( found ) = instance.collections.find( name ) else { continue };
			let state = Collection::state( tx , found.id )?;
			let is_closed = !found.is_written() && instance.follows().closes( account );
			// No page writes what only lambdas do.
			let access = if found.is_written() { Access::Read.min( *access ) } else { *access };
			let new_docs = if is_closed { Encryption::EndToEnd } else { found.encryption };
			let mode = state.modes.get( &account ).map( |mode| mode.to_json( account ) );
			let paths = |fields: &[ Path ]| -> Json {
				fields.iter().map( ToString::to_string ).collect::<Vec<_>>().into()
			};
			let sight = Sight::new( tx , account );
			let group = found.sharing.group.as_ref();
			let group = group
				.map( |name| lists::group_for( &sight , name , lists::NamedBy::Admin ) )
				.transpose()?
				.flatten();
			let can_add = may_add( &sight , role , found.sharing.can_add.as_deref() )?;
			shown.push( Json::object( [
				( "name" , name.as_str().into() ) ,
				( "id" , found.id.into() ) ,
				( "access" , word( access ) ) ,
				( "is_written" , found.is_written().into() ) ,
				( "new_docs" , new_docs.as_str().into() ) ,
				( "has_sealed" , state.has_sealed.into() ) ,
				( "mode" , mode.into() ) ,
				( "filter" , paths( &found.indexes.filter ) ) ,
				( "text" , paths( &found.indexes.text ) ) ,
				( "delete_after" , found.keep.delete_after.map( |time| time.as_secs() ).into() ) ,
				( "is_throwaway" , found.keep.is_throwaway.into() ) ,
				( "seen_by" , found.sharing.seen_by.as_str().into() ) ,
				( "others_can" , found.sharing.others_can.map( Can::as_str ).into() ) ,
				( "group" , group.into() ) ,
				( "can_add" , can_add.into() ) ,
				( "offline" , found.offline.min( offline ).as_str().into() ) ,
				( "clash" , found.clash.as_str().into() ) ,
				( "name_field" , found.keep.name_field.as_ref().map( ToString::to_string ).into() ) ,
			]));
		}
		Ok( shown )
	})?;
	Ok( Json::List( shown ) )
}

impl Apps {
	/// What the shell has to know of the lambdas that a page lists, to let them open docs.
	/// One that is not there is left out.
	fn lambdas_of( &self , page: &Piece , instance: &Instance ) -> Json {
		let pieces = self.pieces();
		// If the sites cannot be read, nothing can be published either.
		let sites = self.public_sites().unwrap_or_default();
		let sites: Vec<_> = sites.into_iter().filter_map( |one| one.allowed ).collect();
		// A lambda can hand what it got to the ones that it calls.
		let publishes = |lambda: &Arc<Piece>| {
			let ( mut found , mut left ) = ( BTreeSet::new() , vec![ Arc::clone( lambda ) ] );
			let mut addresses = BTreeSet::new();
			while let Some( one ) = left.pop() {
				if !found.insert( one.id ) {
					continue;
				}
				let of_one = sites.iter().filter( |site| {
					site.instance == instance.id && site.published_by.contains( &one.id )
				});
				addresses.extend( of_one.map( |site| site.address.clone() ) );
				let next = one.lambdas.iter();
				left.extend( next.filter_map( |name| pieces.find( name , PieceKind::Lambda ).ok() ) );
			}
			addresses.into_iter().collect::<Vec<_>>()
		};
		let found = page
			.lambdas
			.iter()
			.filter_map( |name| Some( ( name , pieces.find( name , PieceKind::Lambda ).ok()? ) ) );
		let shown = found.map( |( name , lambda )| {
			let collections = lambda.collections.iter();
			let collections = collections.map( |( name , access )| ( name.clone() , word( *access ) ) );
			let sign = instance.keys.lambda( lambda.id ).public();
			let addresses = publishes( &lambda );
			let addresses = ( !addresses.is_empty() ).then( || ( "publishes" , addresses.into() ) );
			let about = [
				// As the page lists it, which can be a name from before a rename.
				( "name" , name.as_str().into() ) ,
				( "version" , lambda.version.into() ) ,
				( "sign" , URL_SAFE_NO_PAD.encode( sign.as_bytes() ).into() ) ,
				( "collections" , Json::Object( collections.collect() ) ) ,
			];
			Json::object( about.into_iter().chain( addresses ) )
		});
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
		self.register_visits( registry );
		for ( name , changes , run ) in verbs {
			let apps = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &apps , call , input ) );
		}
	}

	/// The accounts with which a person may open an app, in the order of its instances.
	/// Everything asks here, and nowhere else.
	pub( super ) fn accounts_for( &self , person: Uuid , app: &App ) -> Result<Vec<Member>> {
		let mut found = self.people.accounts_of( person )?;
		found.retain( |member| !member.is_over && app.instances.contains( &member.instance ) );
		let mut may = Vec::new();
		for member in found {
			if self.people.may_open( &member , app.id )? {
				may.push( member );
			}
		}
		let mut found = may;
		// Their own place comes before one as a guest.
		found.sort_by_key( |member| {
			let place = app.instances.iter().position( |id| *id == member.instance );
			( member.stands_for.is_some() , place )
		});
		Ok( found )
	}

	/// Those of these accounts that somebody chooses from. Where they open the app at home, the page
	/// shows the other side too, so there is nothing to choose.
	fn to_choose( all: &[ Member ] ) -> Vec<&Member> {
		let is_home = |id: Uuid| all.iter().any( |one| one.id == id );
		all.iter().filter( |one| !one.stands_for.is_some_and( is_home ) ).collect()
	}

	/// The apps that an account may open now, with what their pages reach.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn reached_by( &self , member: &Member ) -> Result<Vec<Reached>> {
		let mut found = Vec::new();
		for app in self.list() {
			if !app.instances.contains( &member.instance )
				|| !self.people.may_open( member , app.id )?
			{
				continue;
			}
			let mut collections = BTreeMap::<String , Access>::new();
			let own = app.lambdas.iter().filter_map( |id| self.pieces().by_id( *id ) );
			let mut lambdas: BTreeSet<_> = own.map( |lambda| lambda.name.clone() ).collect();
			for page in app.pages.values().filter_map( |id| self.pieces().by_id( *id ) ) {
				for ( name , access ) in &page.collections {
					let had = collections.entry( name.clone() ).or_insert( *access );
					*had = ( *had ).max( *access );
				}
				lambdas.extend( page.lambdas.iter().cloned() );
			}
			found.push( Reached {
				id: app.id ,
				name: app.name.clone() ,
				slug: app.slug.clone() ,
				collections ,
				lambdas ,
			});
		}
		Ok( found )
	}

	/// What a client of an app reaches with an account that can open the app, if the app still lists
	/// it.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn reached_by_client(
		&self ,
		member: &Member ,
		app: Uuid ,
		client: &str ,
	) -> Result<Option<Reached>> {
		let Some( app ) = self.by_id( app ) else { return Ok( None ) };
		let Some( client ) = app.clients.get( client ) else { return Ok( None ) };
		if !app.instances.contains( &member.instance ) || !self.people.may_open( member , app.id )? {
			return Ok( None );
		}
		let own = client.lambdas.iter().filter_map( |id| self.pieces().by_id( *id ) );
		Ok( Some( Reached {
			id: app.id ,
			name: app.name.clone() ,
			slug: app.slug.clone() ,
			collections: client.collections.clone() ,
			lambdas: own.map( |lambda| lambda.name.clone() ).collect() ,
		}))
	}

	/// The app with a slug, and where a client of it can run.
	pub( crate ) fn client_at( &self , slug: &str , client: &str ) -> Option<( Uuid , Vec<String> )> {
		let app = self.find( slug )?;
		Some( ( app.id , app.clients.get( client )?.origins.clone() ) )
	}

	/// The same for an app that is known.
	pub( crate ) fn origins_of( &self , app: Uuid , client: &str ) -> Vec<String> {
		let app = self.by_id( app );
		let client = app.as_ref().and_then( |app| app.clients.get( client ) );
		client.map( |client| client.origins.clone() ).unwrap_or_default()
	}

	/// Whether any client runs there.
	pub( crate ) fn has_client_at( &self , origin: &str ) -> bool {
		let is_there = |client: &Client| is_from( &client.origins , Some( origin ) );
		self.list().iter().any( |app| app.clients.values().any( is_there ) )
	}

	/// What an app says of itself, and what its pages say about their collections.
	pub( crate ) fn told_of( &self , app: Uuid ) -> ( Option<String> , String ) {
		let Some( app ) = self.list().into_iter().find( |one| one.id == app ) else {
			return ( None , String::new() );
		};
		let pages = app.pages.values().filter_map( |id| self.pieces().by_id( *id ) );
		let mut guides: Vec<String> = Vec::new();
		for guide in pages.filter_map( |page| page.guide.clone() ) {
			// Two addresses can show the same page.
			if !guides.contains( &guide ) {
				guides.push( guide );
			}
		}
		( app.description.clone() , guides.join( "\n\n" ) )
	}

	/// The apps that a person can open with any of their accounts, by their names.
	pub( crate ) fn apps_of( &self , person: Uuid ) -> Result<Vec<( Uuid , String )>> {
		let mut found = Vec::new();
		for app in self.list() {
			if self.may_open_any( person , &app )? {
				found.push( ( app.id , app.name.clone() ) );
			}
		}
		found.sort_by_key( |( _ , name )| name.to_lowercase() );
		Ok( found )
	}

	/// Whether an instance has an app now.
	pub( crate ) fn is_in( &self , app: Uuid , instance: Uuid ) -> bool {
		self.by_id( app ).is_some_and( |app| app.instances.contains( &instance ) )
	}

	/// The address of its own that an app has.
	pub( crate ) fn address_of( &self , app: Uuid ) -> Option<String> {
		self.by_id( app )?.address.clone()
	}

	/// What the path of an app begins with in an instance, at the host's address or at its own.
	pub( crate ) fn start_in( &self , app: Uuid , instance: Uuid , is_at_app: bool ) -> Option<String> {
		let app = self.by_id( app )?;
		let instance = self.people.instance( instance )?;
		let mut start = if is_at_app { String::new() } else { format!( "/{}" , app.slug ) };
		// With more than one, the address says which.
		if self.instances_of( &app ).count() > 1 {
			start += &format!( "/~{}" , instance.short_name() );
		}
		Some( start )
	}

	/// Whether a person could open an app if their end date had not come.
	fn is_over_in( &self , person: Uuid , app: &App ) -> Result<bool> {
		let own = self.people.accounts_of( person )?;
		Ok( own.iter().any( |one| one.is_over && app.instances.contains( &one.instance ) ) )
	}

	/// Whether a person may open an app with any of their accounts.
	pub( super ) fn may_open_any( &self , person: Uuid , app: &App ) -> Result<bool> {
		Ok( !self.accounts_for( person , app )?.is_empty() )
	}

	fn home( &self , call: &Call ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let mut shown = Vec::new();
		for app in self.list().into_iter().filter( |app| app.listed ) {
			let accounts = self.accounts_for( person , &app )?;
			if !accounts.is_empty() {
				shown.push( ( app , accounts ) );
			}
		}
		shown.sort_by_key( |( app , _ )| app.name.to_lowercase() );
		let mut items = Vec::new();
		for ( app , accounts ) in shown {
			let ids = Self::to_choose( &accounts );
			let ids: Vec<_> = ids.into_iter().map( |member| Json::from( member.id ) ).collect();
			let mut item = vec![
				( "opens_as" , Json::List( ids ) ) ,
				( "name" , app.name.as_str().into() ) ,
				( "slug" , app.slug.as_str().into() ) ,
				( "icon" , app.icon.clone().into() ) ,
				( "color" , app.color.clone().into() ) ,
				( "description" , app.description.clone().into() ) ,
			];
			if !app.links.is_empty() {
				let links = app.links.iter().map( |( name , address )| {
					let ( name , address ) = ( name.as_str().into() , address.as_str().into() );
					Json::object( [ ( "name" , name ) , ( "address" , address ) ] )
				});
				item.push( ( "links" , Json::List( links.collect() ) ) );
			}
			item.extend( self.way_in( person , &app )? );
			items.push( Json::object( item ) );
		}
		let own = self.people.accounts_of( person )?;
		let own = own.iter().map( |member| self.people.show_account( member ) ).collect();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "accounts" , Json::List( own ) ) ] ) )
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
		let all = self.accounts_for( signed_in.person , &app )?;
		if all.is_empty() && self.is_over_in( signed_in.person , &app )? {
			return Err( Failure::place_ended().into() );
		}
		let member = self.choose( call , input , &app , address.instance , &all )?;
		let instance = self.people.instance( member.instance ).ok_or_else( nowhere )?;
		let ( path , page , view ) = paths::find( &app.pages , address.rest ).ok_or_else( nowhere )?;
		let page = self.pieces().by_id( *page ).ok_or_else( nowhere )?;
		if call.site.app.is_none()
			&& let Some( own ) = &app.address
		{
			// The browser goes there with the account that it has here.
			self.people.use_account( signed_in.session , Some( app.id ) , member.id )?;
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
			accounts: BTreeMap::new() ,
			run: None ,
			is_keyed: false ,
			keyed: None ,
			ending: Ending::default() ,
			visit: None ,
			key: None ,
			alone: None ,
			is_tight: false ,
			opener: None ,
			fetcher: None ,
		};
		let account = member.id;
		let ( key , ends ) = self.people.new_page_key( signed_in.session , reach );
		// The app can have been closed for them before the key was there to end.
		if !self.people.may_open( &self.people.member_in( account )? , app.id )? {
			self.people.end_lost( instance.id )?;
			return Err( nowhere().into() );
		}
		self.people.note_opened( account , app.id )?;
		self.people.counts().opened( &member , app.id , jiff::Timestamp::now() );
		// Last, because an answer that fails takes no cookie along.
		self.people.renew( call )?;
		let mut base =
			if app.address.is_some() { String::new() } else { format!( "/{}" , app.slug ) };
		// With more than one, the address says which, so that a link always opens the right one.
		if self.instances_of( &app ).count() > 1 {
			base += &format!( "/~{}" , instance.short_name() );
		}
		let own = Self::to_choose( &all );
		let own = own.into_iter().map( |member| self.people.show_account( member ) ).collect();
		let is_own = call.site.app.is_some();
		let is_guest = member.stands_for.is_some();
		let sides = self.sides_for( signed_in.session , &app , &page , &member , is_own )?;
		let from_backup = self.people.database().view( restored )?;
		let secret = self.people.page_file_secret( signed_in.session , page.id , page.version );
		Ok( Json::object( [
			(
				"app" ,
				Json::object( [
					( "id" , app.id.into() ) ,
					( "name" , app.name.as_str().into() ) ,
					( "slug" , app.slug.as_str().into() ) ,
					( "icon" , app.icon.clone().into() ) ,
					( "color" , app.color.clone().into() ) ,
				]) ,
			) ,
			( "instance" , instance.to_json() ) ,
			( "base" , base.into() ) ,
			( "page" , path.into() ) ,
			// It stays the same after a release, unlike the address of the files.
			( "piece" , page.id.into() ) ,
			// So that a browser knows whether it keeps these files already.
			( "version" , page.version.into() ) ,
			// So that the shell knows which addresses belong to another page.
			( "pages" , app.pages.keys().cloned().collect::<Vec<_>>().into() ) ,
			( "view" , view.into() ) ,
			( "files" , format!( "/_host/files/{secret}/" ).into() ) ,
			( "key" , key.into() ) ,
			( "key_ends" , ends.into() ) ,
			( "text" , Json::Object( page.texts.clone() ) ) ,
			( "browser" , page.browser.iter().cloned().collect::<Vec<_>>().into() ) ,
			( "me" , Json::object( member.fields() ) ) ,
			// So that a tab knows it if somebody else signs in with another one. No page gets it.
			( "person" , signed_in.person.into() ) ,
			// Those with which this person can open the app.
			( "accounts" , Json::List( own ) ) ,
			( "look" , self.people.look_of( account , Some( app.id ) )? ) ,
			(
				"collections" ,
				collections_of(
					&page.collections ,
					&instance ,
					( account , self.people.role_of( account )? ) ,
					app.offline ,
				)? ,
			) ,
			( "offline" , instance.offline().to_json() ) ,
			( "sides" , Json::List( sides ) ) ,
			( "is_guest" , is_guest.into() ) ,
			( "repo" , page.repo.as_str().into() ) ,
			( "lambdas" , self.lambdas_of( &page , &instance ) ) ,
			( "pick" , self.people.show_pick()? ) ,
			// So that the shell knows why docs can be older than those that it had.
			( "restored" , from_backup.map( FromBackup::to_json ).into() ) ,
		]))
	}

	/// What a page reaches in the instances that are linked with the one it is open in: the collections
	/// with the names that it uses. It calls lambdas there only if the app opens there too. With `is_own`
	/// the page is at the app's own address.
	fn sides_for(
		&self ,
		session: Uuid ,
		app: &App ,
		page: &Piece ,
		member: &Member ,
		is_own: bool ,
	) -> Result<Vec<Json>> {
		let mut sides = Vec::new();
		for side in self.people.sides_of( member )? {
			let Some( instance ) = self.people.instance( side.instance ) else { continue };
			let there = |name: &String| instance.collections.find( name ).is_some();
			let collections: BTreeMap<_ , _> = page
				.collections
				.iter()
				.filter( |( name , _ )| there( name ) )
				.map( |( name , access )| ( name.clone() , *access ) )
				.collect();
			if collections.is_empty() {
				continue;
			}
			let opens = app.instances.contains( &side.instance )
				&& self.people.may_open( &side , app.id )?;
			// The keys at an app's own address are only for accounts that it opens with.
			if is_own && !opens {
				continue;
			}
			let reach = Reach {
				app: app.id ,
				collections: collections.clone() ,
				lambdas: if opens { page.lambdas.clone() } else { BTreeSet::new() } ,
				piece: page.id ,
				name: page.name.clone() ,
				repo: page.repo.clone() ,
				..Reach::of_host( instance.id , side.id )
			};
			let ( key , ends ) = self.people.new_page_key( session , reach );
			let lambdas =
				if opens { self.lambdas_of( page , &instance ) } else { Json::List( Vec::new() ) };
			let whose = ( side.id , self.people.role_of( side.id )? );
			sides.push( Json::object( [
				( "instance" , instance.to_json() ) ,
				( "key" , key.into() ) ,
				( "key_ends" , ends.into() ) ,
				( "me" , Json::object( side.fields() ) ) ,
				( "collections" , collections_of( &collections , &instance , whose , app.offline )? ) ,
				( "offline" , instance.offline().to_json() ) ,
				( "lambdas" , lambdas ) ,
				( "opens" , opens.into() ) ,
			]));
		}
		Ok( sides )
	}

	/// Gives a key to these collections for a screen of the shell. No page is open there.
	/// Without an account it is the first that the owner has in the instance.
	pub( crate ) fn open_data(
		&self ,
		call: &Call ,
		app: Uuid ,
		( instance , account ): ( Uuid , Option<Uuid> ) ,
		names: &BTreeSet<String> ,
		access: Access ,
	) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let instance = self.people.instance( instance ).context( "an instance is gone" )?;
		let member = self.people.member( signed_in.person , instance.id , account )?;
		let member = member.ok_or_else( nowhere )?;
		let collections = names.iter().map( |name| ( name.clone() , access ) ).collect();
		self.open_for( signed_in.session , app , &instance , &member , &collections )
	}

	/// The same for everything that an account can open.
	pub( crate ) fn open_all( &self , session: Uuid , member: &Member ) -> Result<Json> {
		let instance = self.people.instance( member.instance ).context( "an instance is gone" )?;
		let mut collections = BTreeMap::new();
		for ( name , access ) in self.reached_by( member )?.into_iter().flat_map( |app| app.collections )
		{
			let had = collections.entry( name ).or_insert( access );
			*had = access.max( *had );
		}
		self.open_for( session , member.id , &instance , member , &collections )
	}

	fn open_for(
		&self ,
		session: Uuid ,
		app: Uuid ,
		instance: &Instance ,
		member: &Member ,
		collections: &BTreeMap<String , Access> ,
	) -> Result<Json> {
		let account = member.id;
		let reach = Reach {
			app ,
			collections: collections.clone() ,
			..Reach::of_host( instance.id , account )
		};
		let ( key , ends ) = self.people.new_page_key( session , reach );
		let app = self.by_id( app );
		let shown_offline = app.as_ref().map_or( Offline::Edit , |app| app.offline );
		let shown = app.map( |app| {
			Json::object( [
				( "name" , app.name.as_str().into() ) ,
				( "slug" , app.slug.as_str().into() ) ,
			])
		});
		Ok( Json::object( [
			( "app" , shown.unwrap_or_else( || Json::object( [ ( "name" , "".into() ) ] ) ) ) ,
			( "instance" , instance.to_json() ) ,
			( "key" , key.into() ) ,
			( "key_ends" , ends.into() ) ,
			( "me" , Json::object( member.clone().fields() ) ) ,
			(
				"collections" ,
				collections_of(
					collections ,
					instance ,
					( account , self.people.role_of( account )? ) ,
					shown_offline ,
				)? ,
			) ,
			( "lambdas" , Json::List( Vec::new() ) ) ,
			( "repo" , "".into() ) ,
			( "pick" , self.people.show_pick()? ) ,
		]))
	}

	/// The account that opens a page. If the address names an instance, it is one of those there.
	/// Of these it is the one that the shell asks for, or else the one that was used last, or
	/// else the first.
	fn choose(
		&self ,
		call: &Call ,
		input: &Input ,
		app: &App ,
		instance: Option<&str> ,
		all: &[ Member ] ,
	) -> Result<Member> {
		let named = match instance {
			None => None ,
			Some( name ) => {
				let found = self.instances_of( app ).find( |one| one.answers_to( name ) );
				Some( found.ok_or_else( nowhere )?.id )
			}
		};
		let mut fits: Vec<_> =
			all.iter().filter( |one| named.is_none_or( |named| named == one.instance ) ).collect();
		if let Some( named ) = named.filter( |_| fits.is_empty() ) {
			// Whoever was moved away goes on with their old addresses.
			let went = self.people.went_from( call.signed_in()?.person , named )?;
			fits = all.iter().filter( |one| went.contains( &one.id ) ).collect();
		}
		let wrong = |_| Failure::bad_input( "account" , "account must be the ID of an account." );
		let asked = input.optional_text( "account" )?.map( str::parse ).transpose().map_err( wrong )?;
		let asked = asked.map( |id| self.people.now_at( id ) ).transpose()?;
		let last = self.people.last_accounts( call.signed_in()?.session , Some( app.id ) )?;
		let mut wanted = asked.into_iter().chain( last );
		let found = wanted.find_map( |id: Uuid| fits.iter().find( |one| one.id == id ) );
		let found = found.or( fits.first() ).ok_or_else( nowhere )?;
		Ok( Member::clone( found ) )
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
		let Some( person ) = self.people.person_at( session , site )? else {
			let may = self.may_show_files( session , page , site )?;
			return Ok( may.then_some( ( page , version ) ) );
		};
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
