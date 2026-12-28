//! Opens the page of an app for somebody who has a link and no account.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::Result;

use super::open::{ collections_of , nowhere };
use super::{ App , Apps , paths };
use crate::docs::read_bytes;
use crate::encryption::{ KEY_SIZE , Uuid };
use crate::json::Json;
use crate::keys::Ending;
use crate::links::text::Kind as LinkKind;
use crate::links::{ Found , Visit , keys_for , show_open };
use crate::people::{ Instance , Member , Rank as Role };
use crate::wire::{ Access , Call , Failure , Input , Kind , Reach , Registry , Site , Verb };

impl Apps {
	pub( super ) fn register_visits( self: &Arc<Self> , registry: &mut Registry ) {
		let apps = Arc::clone( self );
		let verb = Verb {
			name: "links.open" ,
			callers: &[ Kind::Anyone ] ,
			changes: false ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| apps.open_link( call , input ) );
	}

	/// Finds a link of an app that works, in any of its instances.
	fn find_link( &self , app: &App , link: Uuid ) -> Result<Option<( Arc<Instance> , Found )>> {
		for instance in self.instances_of( app ) {
			let found = self.people.live_link( &instance , link )?;
			if let Some( found ) = found.filter( |found| found.text.app == app.id ) {
				return Ok( Some( ( instance , found ) ) );
			}
		}
		Ok( None )
	}

	/// Gives a key that does only what the link is for. It does not matter who is signed in in this
	/// browser. A link that ended, one that never was and a wrong secret all get the same answer.
	fn open_link( &self , call: &Call , input: &Input ) -> Result<Json> {
		// Not by the link, or whoever tries many would never be stopped.
		if let Some( wait ) = self.people.take_visit( Uuid( [ 0; 16 ] ) , &call.visitor ) {
			return Err( Failure::too_many_requests( wait ).into() );
		}
		let id: Uuid = input.text( "id" )?.parse().map_err( |_| nowhere() )?;
		let secret = <[ u8; KEY_SIZE ]>::try_from( read_bytes( input , "secret" )? );
		let secret = secret.map_err( |_| nowhere() )?;
		let path = input.text( "path" )?;
		let ( app , address ) = if let Some( id ) = call.site.app {
			( self.by_id( id ) , paths::read_at_app( path ).ok_or_else( nowhere )? )
		} else {
			let ( slug , address ) = paths::read( path ).ok_or_else( nowhere )?;
			( self.find( slug ) , address )
		};
		let app = app.ok_or_else( nowhere )?;
		let ( instance , found ) = self.find_link( &app , id )?.ok_or_else( nowhere )?;
		if !found.secret.matches( &secret ) {
			return Err( nowhere().into() );
		}
		let text = found.text;
		let ( path , page , view ) = paths::find( &app.pages , address.rest ).ok_or_else( nowhere )?;
		let page = self.pieces().by_id( *page ).ok_or_else( nowhere )?;
		if call.site.app.is_none()
			&& let Some( own ) = &app.address
		{
			let rest = input.text( "path" )?.strip_prefix( &format!( "/{}" , app.slug ) );
			let rest = rest.unwrap_or_default().trim_end_matches( '/' );
			return Ok( Json::object( [ ( "address" , format!( "{own}{rest}" ).into() ) ] ) );
		}

		let all = instance.collections.all();
		let mut collections: BTreeMap<String , Access> = BTreeMap::new();
		for name in page.collections.keys() {
			let known = all.iter().find( |one| one.name == *name );
			if known.is_some_and( |one| text.collections.contains( &one.id ) ) {
				collections.insert( name.clone() , Access::Read );
			}
		}
		let lambdas = if text.lambdas { page.lambdas.clone() } else { BTreeSet::new() };
		let visit = Visit {
			link: id ,
			kind: text.kind ,
			lambdas: text.lambdas ,
			drop: text.drop ,
			handshake: call.handshake ,
		};
		let reach = Reach {
			instance: instance.id ,
			account: id ,
			app: app.id ,
			collections: collections.clone() ,
			lambdas ,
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
			visit: Some( Arc::new( visit ) ) ,
			key: None ,
			alone: None ,
			is_tight: false ,
			opener: None ,
			fetcher: None ,
		};
		let ( key , ends ) = self.people.new_page_key( id , reach );
		let secret = self.people.page_file_secret( id , page.id , page.version );
		let mut base =
			if app.address.is_some() { String::new() } else { format!( "/{}" , app.slug ) };
		if self.instances_of( &app ).count() > 1 {
			base += &format!( "/~{}" , instance.short_name() );
		}
		// Nothing here says who made it or who else there is.
		let mut link = vec![
			( "id" , id.into() ) ,
			( "kind" , text.kind.as_str().into() ) ,
			( "ends" , text.ends.into() ) ,
			( "lambdas" , text.lambdas.into() ) ,
		];
		instance.database.view( |tx| {
			if let ( LinkKind::Send , Some( drop ) ) = ( text.kind , text.drop ) {
				let ( public , ends ) = show_open( tx , drop )?;
				let parts =
					[ ( "id" , drop.into() ) , ( "public" , public.into() ) , ( "ends" , ends.into() ) ];
				link.push( ( "box" , Json::object( parts ) ) );
			} else {
				let ids = text.collections.iter().map( |id| Json::from( *id ) ).collect();
				link.push( ( "list" , text.list.into() ) );
				link.push( ( "collections" , Json::List( ids ) ) );
				link.push( ( "public" , text.key.clone().into() ) );
				link.push( ( "keys" , keys_for( tx , id )? ) );
			}
			anyhow::Ok( () )
		})?;
		Ok( Json::object( [
			(
				"app" ,
				Json::object( [
					( "id" , app.id.into() ) ,
					( "name" , app.name.as_str().into() ) ,
					( "slug" , app.slug.as_str().into() ) ,
					( "icon" , app.icon.clone().into() ) ,
				]) ,
			) ,
			( "instance" , Json::object( [ ( "id" , instance.id.into() ) , ( "name" , "".into() ) ] ) ) ,
			( "base" , base.into() ) ,
			( "page" , path.into() ) ,
			( "piece" , page.id.into() ) ,
			( "pages" , app.pages.keys().cloned().collect::<Vec<_>>().into() ) ,
			( "view" , view.into() ) ,
			( "files" , format!( "/_host/files/{secret}/" ).into() ) ,
			( "key" , key.into() ) ,
			( "key_ends" , ends.into() ) ,
			( "text" , Json::Object( page.texts.clone() ) ) ,
			( "me" , Json::object( Member::visitor( instance.id , id ).fields() ) ) ,
			( "accounts" , Json::List( Vec::new() ) ) ,
			( "look" , self.people.look_of( id , Some( app.id ) )? ) ,
			( "collections" , collections_of( &collections , &instance , ( id , Role::Viewer ) )? ) ,
			( "repo" , "".into() ) ,
			( "lambdas" , Json::List( Vec::new() ) ) ,
			( "link" , Json::object( link ) ) ,
		]))
	}

	/// The same as for a session, for the files of a page that a link opened.
	pub( super ) fn may_show_files( &self , link: Uuid , page: Uuid , site: &Site ) -> Result<bool> {
		for app in self.list() {
			let is_here = app.site().as_ref() == site.of_app();
			let has_it = is_here && app.pages.values().any( |one| *one == page );
			if has_it && self.find_link( &app , link )?.is_some() {
				return Ok( true );
			}
		}
		Ok( false )
	}
}
