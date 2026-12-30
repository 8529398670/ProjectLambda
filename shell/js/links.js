// Links for people with no account, and drop boxes, for those who make them. The secrets of a
// link are made here, and are only in its address. Nobody can read that a second time.
const Links = {
	VERBS: { "links.make": "make" , "links.list": "list" , "links.stop": "stop" , "boxes.make": "makeBox" , "boxes.list": "boxes" , "boxes.close": "closeBox" , "entries.add": "add" , "entries.list": "entries" , "entries.delete": "remove" },
	READS: new Set( [ "links.list" , "boxes.list" , "entries.list" ] ),
	// How often something starts over because somebody was faster.
	TRIES: 10,
	// The largest entry, in bytes.
	ENTRY: 64 * 1024,

	// The entries that this tab has begun to send, by their IDs.
	begun: new Set(),

	// answer gives the envelope for a request of a page.
	async answer( page , { verb , input , idempotency_key } , act ) {
		const isRead = this.READS.has( verb );
		Docs.writing += isRead ? 0 : 1;
		try {
			if ( !Fields.isObject( input ) ) throw Docs.failure( 400 , "bad_request" , "The input must be an object." );
			const result = await this[ this.VERBS[ verb ] ]( page , input , act , idempotency_key );
			return { status: 200 , request_id: Transport.newId() , result };
		} catch ( error ) {
			// A second try of these would make another one.
			return Docs.failed( page , error , ![ "links.make" , "boxes.make" ].includes( verb ) );
		} finally {
			Docs.writing -= isRead ? 0 : 1;
		}
	},

	// Making links.

	// make gives the address of a new link: a view link for one doc or for the docs of a group, or
	// a send link for a drop box. The person is asked first, unless `isAsked`.
	async make( page , input , act , _ , isAsked = false ) {
		const view = input.view ?? page.view;
		if ( !Page.isView( view ) ) throw Fields.wrong( "view" , "A view starts with a / and has only letters, digits and signs that need no % in an address." );
		const ends = ( input.ends ?? null ) === null ? undefined : Docs.time( input.ends );
		const lambdas = input.lambdas ?? false;
		if ( typeof lambdas !== "boolean" ) throw Fields.wrong( "lambdas" , "lambdas must be true or false." );
		const context = await Sharing.open( page );
		const what = await this.whatOf( page , context , input , lambdas );
		if ( !isAsked ) {
			const lines = [ Text.get( what.ask , { app: page.app.name , name: what.name } ) , lambdas && Text.get( "links.ask_lambdas" ) , ends && Text.get( "links.ask_ends" , { time: Build.time( ends ) } ) ];
			await Sharing.ask( page , "links.ask_heading" , lines.filter( Boolean ).join( " " ) , "links.yes" );
		}
		const [ id , secret ] = [ Transport.newId() , Crypt.random( 32 ) ];
		const text = { id , kind: what.kind , app: page.app.id , ...ends && { ends } , ...lambdas && { lambdas } };
		const rest = what.kind === "send" ? await this.saveSend( context , text , secret , what.box ) : await this.saveView( context , text , secret , await what.list( act ) , what.collections );
		const tail = `/_${what.kind}/${id}#${Crypt.base64( secret )}.${rest}.${Crypt.fingerprint( Transport.hostKey() )}`;
		Crypt.wipe( secret );
		return { id , address: location.origin + Page.pathOf( page , view ).replace( /\/$/ , "" ) + tail , ends: ends ?? null };
	},

	// whatOf reads what a link is for, and checks that this account can give it.
	async whatOf( page , context , input , lambdas ) {
		const isFor = [ "box" , "group" , "id" ].filter( ( name ) => ( input[ name ] ?? null ) !== null );
		if ( isFor.length !== 1 ) throw Fields.wrong( "id" , "A link is for one of these: the ID of a doc, a group or a box." );
		if ( input.box ) {
			if ( lambdas ) throw Fields.wrong( "lambdas" , "Only a view link can let a page use lambdas." );
			const box = await this.boxOf( page , input );
			return { kind: "send" , box , ask: "links.ask_send" , name: await this.nameOf( page , box.place ) };
		}
		if ( input.group ) {
			const names = Fields.list( input , "collections" );
			if ( names.length === 0 ) throw Fields.wrong( "collections" , "Say which collections of the group the link shows." );
			const collections = names.map( ( collection ) => Docs.collection( page , { collection } ) );
			const group = await Sharing.groupNamed( context , Docs.text( input , "group" ) );
			if ( !group ) throw Sharing.refuse( "bad_list" , "You are in no such group." , 400 );
			await Sharing.group( context , group );
			this.needManager( context , group );
			const found = await Sharing.names( context , [ group ] );
			await Sharing.sureOf( page , context , [] , [ group ] );
			return { kind: "view" , collections , list: () => group , ask: "links.ask_group" , name: Sharing.sayOf( found , group ) };
		}
		const collection = Docs.collection( page , input , true );
		const id = Docs.checkId( Docs.text( input , "id" ) , "id" );
		const item = await Sharing.itemOf( page , collection , id );
		if ( item.list ) await context.lists.load( context.ask , [ { id: item.list.id } ] , true );
		if ( !Sharing.rightsOf( context , item ).manages ) throw Sharing.refuse( "not_allowed" , "Only somebody who manages the doc can make a link." );
		return { kind: "view" , collections: [ collection ] , list: ( act ) => this.ownList( page , context , collection , id , act ) , ask: "links.ask_doc" , name: await this.nameOf( page , { collection , id } ) };
	},

	needManager( { lists } , id ) {
		if ( !lists.rights( id )?.manages || lists.isHosts( id ) ) throw Sharing.refuse( "not_allowed" , "Only somebody who manages the group can make a link." );
	},

	// nameOf is how a question calls a doc.
	async nameOf( page , { collection , id } ) {
		const doc = await Docs.answer( page , { verb: "docs.get" , input: { collection: collection.name , id } } );
		return ( doc.result && Fields.nameOf( doc.result.data , collection.name_field ) ) || id;
	},

	// ownList gives the list that is for one doc alone, and puts the doc under it. The link must
	// not show whatever else is under the one that it had.
	async ownList( page , context , collection , id , act ) {
		const { lists , me } = context;
		const item = await Sharing.itemOf( page , collection , id );
		const isOwn = item.list && Array.from( { length: Sharing.TRIES } , ( _ , at ) => Crypt.listFor( "list.doc" , [ collection.id , item.uuid ] , String( at ) ) ).includes( item.list.id );
		const members = await Sharing.membersOf( context , item );
		if ( isOwn && lists.rights( item.list.id )?.manages ) return item.list.id;
		const all = Sharing.apply( members , [ Sharing.manager( me ) ] );
		const list = await Sharing.saveOwn( page , context , collection , item , ( now ) => now , all );
		if ( item.list?.id !== list ) await Sharing.move( page , collection , item , list , act );
		return list;
	},

	async saveView( context , about , secret , list , collections ) {
		const { lists , ask } = context;
		const ids = [ ...new Set( collections.map( ( { id } ) => id ) ) ].sort();
		const own = Crypt.random( 32 );
		const publicKey = Crypt.base64( Crypt.boxPair( own ).publicKey );
		const text = { ...about , list , collections: ids , key: publicKey };
		await lists.load( ask , [ { id: list } ] , true );
		await Sharing.proven( context , list );
		await this.save( context , text , secret , () => {
			const to = lists.newest( list ).secret.number;
			return { from: 1 , to , key: this.sealKeys( lists , text , 1 , to ) };
		} , [ { id: list } ] );
		if ( about.ends ) await lists.end( list , Date.parse( about.ends ) );
		const rest = Crypt.base64( own );
		Crypt.wipe( own );
		return rest;
	},

	async saveSend( context , about , secret , { id , publicKey } ) {
		await this.save( context , { ...about , box: id } , secret , () => ( {} ) , [] );
		return Crypt.fingerprint( publicKey );
	},

	// save signs a link and gives it to the host. `keys` gives the secrets that go along.
	async save( context , about , secret , keys , wanted ) {
		const text = JSON.stringify( about );
		await this.keep( about.id , text );
		await Firsts.keep( "own_links" , about.id , Crypt.hashText( text ) );
		for ( let left = this.TRIES; ; left-- ) {
			const { newest , all } = context.lists.keys;
			const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "link.text" , [ text ] ) );
			try {
				return await context.ask( "links.make" , { text , signature , key_number: newest , secret: Crypt.hashBytes( secret ) , ...keys() } );
			} catch ( error ) {
				if ( error.code !== "changed" || left === 0 ) throw error;
				context.lists.keys = await Keys.of( context.me , true );
				if ( wanted.length > 0 ) await context.lists.load( context.ask , wanted , true );
			}
		}
	},

	// sealKeys seals some secrets of a list to the key in a link: for each one after the other,
	// what the docs of each collection are sealed with. So the link opens nothing else.
	sealKeys( lists , { id , list , collections , key } , from , to ) {
		const numbers = Array.from( { length: to - from + 1 } , ( _ , at ) => from + at );
		const all = numbers.flatMap( ( number ) => collections.map( ( collection ) => lists.forCollection( list , number , collection ) ) );
		const joined = Crypt.join( ...all );
		const sealed = Crypt.sealBox( Crypt.fromBase64( key ) , "link.keys" , [ id , from , to ] , joined );
		Crypt.wipe( joined , ...all );
		return Crypt.base64( sealed );
	},

	// Looking after them.

	// check gives what a link says, if whoever made it signed that. It is null for one that this
	// browser does not take for theirs.
	async check( { me , ask } , { id , text , signature , by , key_number } ) {
		const signer = await Trust.signerOf( me , ask , by , key_number );
		if ( !signer || !await Crypt.check( signer , "link.text" , [ text ] , Crypt.fromBase64( signature ) ) ) return null;
		const link = JSON.parse( text );
		return link.id === id ? link : null;
	},

	// keep notes a link that counts, and isKept says whether this browser did that. Its text cannot be
	// another one later.
	keep( id , text ) {
		return Firsts.keep( "links" , id , Crypt.hashText( text ) );
	},

	unkeep( id ) {
		return Firsts.keep( "links" , id , null );
	},

	async isKept( id , text ) {
		return await Firsts.of( "links" , id ) === Crypt.hashText( text );
	},

	// isOwn says whether this browser made it.
	async isOwn( id , text ) {
		return await Firsts.of( "own_links" , id ) === Crypt.hashText( text );
	},

	// isProven says whether a link that `check` took gets what is new: if the newest key of whoever made it
	// signed it, or if this browser saw it when that was so. A device that was removed can still sign
	// one with an older key.
	async isProven( { lists } , { id , text , by , key_number } ) {
		if ( key_number < lists.newestOf( by ) ) return this.isKept( id , text );
		if ( !await this.isKept( id , text ) ) await this.keep( id , text );
		return true;
	},

	// list gives the links that show a doc or a group, or that lead to a box. Without any of these
	// it gives all that this account can see.
	async list( page , input ) {
		const context = await Sharing.open( page );
		let only = {};
		if ( input.box ) only = { box: Docs.text( input , "box" ) };
		else if ( input.group ) only = { list: await Sharing.groupNamed( context , Docs.text( input , "group" ) ) };
		else if ( input.id ) {
			const item = await Sharing.itemOf( page , Docs.collection( page , input ) , Docs.checkId( Docs.text( input , "id" ) , "id" ) );
			only = { list: item.list?.id ?? null };
		}
		if ( Object.values( only ).includes( null ) ) return { items: [] };
		const { items } = await context.ask( "links.list" , only );
		const names = await Sharing.names( context , [ ...new Set( items.map( ( { by } ) => by ) ) ] );
		const shown = [];
		for ( const item of items ) {
			let link = null;
			try { link = await this.check( context , item ); } catch ( error ) { console.error( error ); }
			if ( !link ) continue;
			await this.isProven( context , item );
			const collections = ( link.collections ?? [] ).map( ( id ) => page.collections.find( ( one ) => one.id === id )?.name ).filter( Boolean );
			shown.push( { id: item.id , kind: link.kind , by: item.by , name: Sharing.nameOf( names , item.by ) , made: item.made , ends: link.ends ?? null , works: item.works , lambdas: link.lambdas === true , ...link.kind === "view" ? { list: link.list , collections } : { box: link.box } } );
		}
		return { items: shown };
	},

	// stop ends a link. What it showed gets a new secret, so that what comes later stays closed
	// even to somebody who gets it another way. What it showed is what its own text says, because the
	// host could name something else, or nothing.
	async stop( page , input ) {
		const id = Sharing.idOf( input );
		const context = await Sharing.open( page );
		await Store.keep( "stopped" , id , true );
		const { items } = await context.ask( "links.list" , {} );
		const shown = items.find( ( one ) => one.id === id );
		const link = shown && await this.check( context , shown );
		await context.ask( "links.stop" , { id } );
		if ( !link ) throw Firsts.bad( "The host did not show what the link was for. Whoever has it may still see what is new." );
		if ( link.kind !== "view" ) return {};
		const { lists } = context;
		await lists.load( context.ask , [ { id: link.list } ] , true );
		// Somebody else can manage it now, and then their browser does it.
		if ( !lists.rights( link.list )?.manages || lists.isHosts( link.list ) ) return {};
		await lists.end( link.list , Date.now() );
		await Sharing.renew( page , context , { id: link.list , due: true , gone: [] , waiting: [] } );
		return {};
	},

	// follow seals the new secret of a list for its links, right after it was made.
	async follow( context , list ) {
		try {
			const { links } = await context.ask( "lists.due" , {} );
			await this.keepUp( context , links.filter( ( { text } ) => JSON.parse( text ).list === list ) );
		} catch ( error ) {
			// The next browser that looks after the list does it.
			console.error( error );
		}
	},

	// keepUp seals the secrets that links do not have yet. Only one counts that is proven, that somebody
	// signed who manages the list, and that nobody has stopped in this browser.
	async keepUp( context , links ) {
		const { lists , ask } = context;
		for ( const shown of links ) {
			if ( await Store.kept( "stopped" , shown.id ) ) continue;
			const link = await this.check( context , shown );
			if ( link?.kind !== "view" || !await this.isProven( context , shown ) || link.ends && Date.parse( link.ends ) <= Date.now() ) continue;
			await lists.load( ask , [ { id: link.list } ] , true );
			if ( !lists.isProven( link.list ) || !lists.rights( link.list )?.manages || !lists.rights( link.list , shown.by )?.manages ) continue;
			const to = lists.newest( link.list ).secret.number;
			if ( shown.from <= to ) await ask( "links.keys" , { id: link.id , from: shown.from , to , key: this.sealKeys( lists , link , shown.from , to ) } );
		}
	},

	// Drop boxes.

	// makeBox makes one for a doc. Its key is sealed as that of a file is.
	async makeBox( page , input , act ) {
		const place = await Files.place( page , input , true );
		const { collection , id: doc } = place;
		const ends = ( input.ends ?? null ) === null ? undefined : Docs.time( input.ends );
		const [ id , secret ] = [ Transport.newId() , Crypt.random( 32 ) ];
		const about = { collection: collection.name , doc , id , public: Crypt.base64( Crypt.boxPair( secret ).publicKey ) , ends , most: input.most ?? undefined };
		return Docs.inTurn( [ place ] , async () => {
			for ( let left = this.TRIES; ; left-- ) {
				try {
					await Files.renew( page , place , act );
					await Docs.ask( page , "boxes.make" , { ...about , ...this.sealSecret( place , id , secret ) } );
					if ( place.item ) Files.keep( place );
					Crypt.wipe( secret );
					return { id };
				} catch ( error ) {
					if ( error.code !== "changed" || left === 0 ) throw error;
					if ( error.details.key_number ) await place.copy.open( true );
					await Files.lookAgain( page , place );
				}
			}
		});
	},

	sealSecret( { item , copy } , id , secret ) {
		if ( !item ) return { key: Crypt.base64( secret ) };
		const keys = copy.filesKeysOf( item );
		const key = Crypt.base64( Crypt.seal( keys.at( -1 ) , "box.key" , [ item.uuid , id ] , secret ) );
		Crypt.wipe( ...keys );
		return { key , revision: item.revision };
	},

	// open gives the pair of a box. Its public half follows from the secret, whatever the host says.
	open( { item , copy } , { id , key , secret , older_keys } ) {
		let opened;
		if ( item ) {
			const keys = copy.filesKeysOf( item );
			if ( !key || !keys[ older_keys ] ) throw new CannotOpen();
			opened = Crypt.open( keys[ older_keys ] , "box.key" , [ item.uuid , id ] , Crypt.fromBase64( key ) );
			Crypt.wipe( ...keys );
		} else {
			opened = Crypt.fromBase64( secret );
		}
		const pair = Crypt.boxPair( opened );
		Crypt.wipe( opened );
		return pair;
	},

	async boxes( page , input ) {
		const { collection , id } = await Files.place( page , input , false );
		const { items } = await Docs.ask( page , "boxes.list" , { collection: collection.name , doc: id } );
		return { items: items.map( ( { id , by , made , ends , most , is_open , count } ) => ( { id , by , made , ends , most , is_open , count } ) ) };
	},

	// boxOf finds a box of the doc that an input names, and opens it.
	async boxOf( page , input ) {
		const wanted = Docs.text( input , "box" );
		const place = await Files.place( page , input , false );
		for ( let isLast = false; ; isLast = true ) {
			const { items } = await Docs.ask( page , "boxes.list" , { collection: place.collection.name , doc: place.id } );
			const found = items.find( ( { id } ) => id === wanted );
			if ( !found ) throw Docs.failure( 404 , "not_found" , "There is no such drop box." );
			try { return { id: wanted , place , ...this.open( place , found ) }; } catch ( error ) {
				if ( !( error instanceof CannotOpen ) && !( error instanceof TypeError ) || isLast ) {
					console.error( error );
					throw Files.bad( wanted );
				}
				// The doc can have got a new key meanwhile.
				await Files.lookAgain( page , place );
			}
		}
	},

	async closeBox( page , input ) {
		await Docs.ask( page , "boxes.close" , { box: Docs.text( input , "box" ) } );
		return {};
	},

	// add puts something into a box. A page that a send link opened has no other.
	async add( page , input , act , key ) {
		const { id: box , publicKey } = page.link ? { id: page.link.box , publicKey: page.link.key } : await this.boxOf( page , input );
		if ( input.data === undefined ) throw Fields.wrong( "data" , "data is missing." );
		const data = Crypt.utf8( JSON.stringify( input.data ) );
		if ( data.length > this.ENTRY ) throw Docs.failure( 413 , "too_big" , `An entry can have ${this.ENTRY} bytes at most.` , { limit: this.ENTRY , size: data.length } );
		// The page sends the same request again when an answer got lost, and that is the same entry.
		const id = ListText.isId( key ) ? key : Transport.newId();
		const isAgain = this.begun.has( id );
		this.begun.add( id );
		try {
			await Docs.ask( page , "entries.add" , { ...!page.link && { box } , id , sealed: Crypt.base64( Crypt.sealBox( publicKey , "box.entry" , [ box , id ] , data ) ) } );
		} catch ( error ) {
			if ( !isAgain || error.code !== "bad_input" || error.details.field !== "id" ) throw error;
		}
		return { id };
	},

	// entries gives what is in a box. Anybody with the link can send something that does not open,
	// and that is there without its data.
	async entries( page , input ) {
		const pair = await this.boxOf( page , input );
		const { items , next } = await Docs.ask( page , "entries.list" , { box: pair.id , after: input.cursor || undefined , limit: input.limit ?? undefined } );
		const shown = items.map( ( { id , at , by , sealed } ) => {
			try {
				const data = Crypt.openBox( pair , "box.entry" , [ pair.id , id ] , Crypt.fromBase64( sealed ) );
				return { id , at , by , data: JSON.parse( new TextDecoder( "utf-8" , { fatal: true } ).decode( data ) ) };
			} catch ( error ) {
				console.debug( error );
				return { id , at , by , data: null , is_broken: true };
			}
		});
		Crypt.wipe( pair.privateKey );
		return { items: shown , next: next ?? "" };
	},

	async remove( page , input ) {
		await Docs.ask( page , "entries.delete" , { box: Docs.text( input , "box" ) , ids: Fields.list( input , "ids" ) } );
		return {};
	},
};
