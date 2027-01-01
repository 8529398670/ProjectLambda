// What the page that is open hears by itself: which docs changed, what others send to it, and who
// has a doc open. One stream of the host brings all of it, for as long as the page can be seen.
const Live = {
	// How long after the page was hidden its stream ends, in milliseconds.
	HIDDEN: 10_000,
	// How often this browser says that a doc is still open.
	PULSE: 15_000,
	// How long a page waits for the stream when it wants to send something.
	WAIT: 10_000,
	// A message that was sent longer ago is not new, whatever the host says.
	OLD: 10 * 60 * 1000,
	// The longest message, in bytes.
	MOST: 16 * 1024,
	MOST_OWN: 2000,

	// What this tab did last, by the IDs of the actions.
	own: new Set(),
	page: null,
	// Ends the stream that there is.
	stop: null,
	// The ID of the stream, and who waits for it.
	id: null,
	waiting: [],
	// The ID of the newest one, also after it broke.
	last: null,
	timer: 0,
	// What came is worked on one after the other.
	running: Promise.resolve(),
	// The docs and groups that the page listens to, by the ID that the host uses for each.
	places: new Map(),
	// Who is at a place that the host answered about before this knew the place, by its ID.
	early: new Map(),
	// What stands for this tab in the messages that it sends.
	from: "",
	// The same for each side of the page, with a stream of its own.
	besides: [],

	start() {
		document.addEventListener( "visibilitychange" , () => {
			clearTimeout( this.timer );
			if ( document.hidden ) this.timer = setTimeout( () => this.close() , this.HIDDEN );
			else this.open();
		});
		setInterval( () => this.pulse() , this.PULSE );
		document.getElementById( "news-again" ).addEventListener( "click" , () => {
			const page = Page.current;
			this.hideLine();
			if ( page ) Page.again( page );
		});
		document.getElementById( "news-close" ).addEventListener( "click" , () => this.hideLine() );
	},

	// did notes what this tab does, so that it does not hear of that as somebody else's.
	did( { action_id , part_of } ) {
		for ( const id of [ action_id , part_of ] ) if ( id ) this.own.add( id );
		for ( const id of this.own ) {
			if ( this.own.size <= this.MOST_OWN ) return;
			this.own.delete( id );
		}
	},

	// begin is for a page that was opened, and end for when it is closed.
	begin( page ) {
		this.end();
		this.page = page;
		this.from = Transport.newId();
		// Up to where it knows every change of each collection, in the words of the host.
		page.at = {};
		// What it said last about the lists of each: one text for the rights of this person, and
		// one for who is on them.
		page.lists = {};
		for ( const side of page.sides ) this.beside( side );
		if ( !document.hidden ) this.open();
	},

	// beside begins for a side of the page that is open, and leaveSide ends that.
	beside( side ) {
		const live = Object.assign( Object.create( this ) , { page: side , stop: null , id: null , waiting: [] , last: null , timer: 0 , running: Promise.resolve() , places: new Map() , early: new Map() , from: Transport.newId() , besides: [] } );
		side.live = live;
		this.besides.push( live );
		if ( !document.hidden ) live.open();
	},

	leaveSide( side ) {
		this.besides = this.besides.filter( ( one ) => one !== side.live );
		side.live.close();
		for ( const id of side.live.places.keys() ) this.tell( side.main , { event: "left" , place: id } );
		side.live.page = null;
	},

	end() {
		clearTimeout( this.timer );
		this.close();
		for ( const live of this.besides ) live.page = null;
		this.besides = [];
		this.page = null;
		this.places.clear();
		this.early.clear();
		this.last = null;
		this.hideLine();
	},

	// forget is for a page that loaded again. It listens to nothing yet.
	forget( page ) {
		if ( page !== this.page ) return;
		for ( const live of [ this , ...this.besides ] ) for ( const id of [ ...live.places.keys() ] ) live.leave( id );
		page.watches = false;
		page.reads = new Set();
		this.hideLine();
	},

	close() {
		for ( const live of this.besides ) live.close();
		this.stop?.abort();
		this.stop = null;
		this.id = null;
	},

	async open() {
		const { page } = this;
		for ( const live of this.besides ) live.open();
		if ( !page || this.stop ) return;
		const stop = this.stop = new AbortController();
		const { signal } = stop;
		for ( let tried = 0; !signal.aborted; tried++ ) {
			// A page that opened without the host has none yet.
			if ( !page.key ) {
				await Away.until( signal );
				const problem = signal.aborted ? null : await Page.renew( page , null );
				if ( signal.aborted ) return;
				if ( problem && !Jobs.isPassing( problem ) ) break;
				if ( problem ) {
					await Jobs.rest( Jobs.FIRST_WAIT * 2 ** Math.min( tried , 4 ) , signal );
					continue;
				}
			}
			const key = page.key;
			const hear = ( event ) => {
				tried = 0;
				if ( !signal.aborted ) this.hear( page , event );
			};
			const envelope = await Transport.follow( { verb: "live.open" , input: { after: page.at , ...this.last && { old: this.last } } , key } , hear , signal );
			if ( signal.aborted ) return;
			this.id = null;
			if ( envelope.error?.code === "key_expired" && envelope.error.source === "host" ) {
				// Nobody can use the page any more, and the next thing it asks for says so.
				if ( await Page.renew( page , key ) ) break;
			} else if ( envelope.error?.code === "bad_input" ) {
				// The host was put back, and does not know the positions.
				page.at = {};
			} else if ( envelope.error && !Jobs.isPassing( envelope ) ) break;
			const least = ( envelope.error?.retry_after ?? 0 ) * 1000;
			await Jobs.rest( Math.max( least , Math.min( Jobs.FIRST_WAIT * 2 ** tried , Jobs.LONGEST_WAIT ) * ( 0.75 + Math.random() / 2 ) ) , signal );
		}
		if ( this.stop === stop ) this.stop = null;
	},

	// Hearing.

	hear( page , event ) {
		const work = {
			open: () => this.opened( page , event ),
			changed: () => this.changed( page , event ),
			lists: () => this.listed( page , event ),
			message: () => this.message( page , event ),
			here: () => this.whoIsHere( page , event ),
			left: () => this.left( page , event ),
			missed: () => Frame.tell( { event: "missed" } ),
			notices: () => Bell.ask(),
			notes: () => Bell.ask(),
		}[ event.kind ];
		if ( event.kind === "open" ) this.id = this.last = event.id;
		this.running = this.running.then( () => page === this.page && work?.() ).catch( ( error ) => console.error( error ) );
	},

	async opened( page , { id , at } ) {
		// What changed between the first look of the page and now is in no event.
		const unknown = Object.keys( at ).filter( ( name ) => !Object.hasOwn( page.at , name ) );
		page.at = { ...at };
		// Nor is what the person was told during a break, such as that maintenance is over.
		if ( page.wasHeard ) Bell.ask();
		page.wasHeard = true;
		for ( const wake of this.waiting.splice( 0 ) ) wake();
		for ( const collection of unknown ) this.tell( page , { event: "fresh" , collection , all: true , ids: [] } );
		for ( const place of [ ...this.places.values() ] ) {
			if ( id !== this.id ) return;
			await this.join( page , place ).catch( ( error ) => {
				if ( error.code === "not_found" && id === this.id ) this.left( page , place );
				else console.debug( error );
			});
		}
		if ( this.places.size > 0 ) Frame.tell( { event: "missed" } );
	},

	// tell says it to the page, unless that shows how something was.
	tell( page , event ) {
		if ( Page.isShown( page ) && !page.past ) Frame.tell( event );
	},

	async changed( page , { collection: name , docs , lost , next } ) {
		page.at[ name ] = next;
		for ( const place of this.places.values() ) if ( docs.some( ( { uuid } ) => uuid === place.id ) ) place.key = undefined;
		const collection = page.collections.find( ( one ) => one.name === name );
		if ( !collection || page.past ) return;
		const real = await this.realOf( page , collection , docs , lost );
		this.tell( page , { event: "fresh" , collection: name , all: lost.length > 0 , ids: docs.map( ( { id } ) => id ) } );
		if ( real.length === 0 || !Page.isShown( page ) || page.past ) return;
		if ( page.hears ) Frame.tell( { event: "changed" , isFromOthers: true , docs: real.map( ( { id , deleted } ) => ( { collection: name , id , deleted } ) ) } );
		else if ( !page.watches && page.reads.has( name ) ) document.getElementById( "news" ).hidden = false;
	},

	// listed is for rights that changed while the docs stayed as they were, also during a break.
	listed( page , { lists } ) {
		for ( const [ name , now ] of Object.entries( lists ) ) {
			const before = page.lists[ name ];
			page.lists[ name ] = now;
			if ( !before ) continue;
			if ( before[ 1 ] !== now[ 1 ] ) this.tell( page , { event: "access" , collection: name } );
			if ( before[ 0 ] === now[ 0 ] ) continue;
			this.others( page , name );
		}
	},

	// others is for a collection where other docs can be open now.
	others( page , name ) {
		this.tell( page , { event: "fresh" , collection: name , all: true , ids: [] } );
		if ( !Page.isShown( page ) || page.past ) return;
		if ( page.hears ) Frame.tell( { event: "changed" , isFromOthers: true , docs: [] } );
		else if ( !page.watches && page.reads?.has( name ) ) document.getElementById( "news" ).hidden = false;
	},

	othersThan( page , names ) {
		for ( const name of names ) this.others( page , name );
	},

	// realOf leaves out what this tab did itself, and docs that say what they said before. Such a
	// one got another key.
	async realOf( page , collection , docs , lost ) {
		const others = docs.filter( ( { action } ) => !this.own.has( action ) );
		const copy = Docs.copy( page , collection );
		if ( await Docs.isPlain( page , collection ) && !copy.hasSealed ) return [ ...others , ...lost.length > 0 ? this.lostOf( copy , lost ) : [] ];
		await copy.load();
		const showed = ( uuid ) => {
			const doc = copy.docs.get( uuid );
			if ( !doc || !copy.isThere( doc ) ) return { text: null };
			try { return { text: JSON.stringify( copy.dataOf( doc ) ) , revision: doc.item.revision }; } catch { return { text: "" }; }
		};
		const gone = this.lostOf( copy , lost );
		const before = new Map( others.map( ( { uuid } ) => [ uuid , showed( uuid ) ] ) );
		try { await Docs.sync( page , collection ); } catch ( error ) {
			// The page is told when it asks for them itself.
			console.debug( error );
			return [ ...others , ...gone ];
		}
		const isReal = ( { uuid , revision , files } ) => {
			const old = before.get( uuid );
			// It is here already, so nobody can tell what is new in it.
			return files || old.revision >= revision || old.text !== showed( uuid ).text;
		};
		return [ ...others.filter( isReal ) , ...gone ];
	},

	// lostOf names the docs that this browser had and that the account cannot read any more.
	lostOf( copy , lost ) {
		const isLost = ( { item } ) => lost.some( ( { uuid , list } ) => uuid ? uuid === item.uuid : list === item.list?.id );
		return [ ...copy.docs.values() ].filter( ( doc ) => copy.isThere( doc ) && isLost( doc ) ).map( ( { item: { id , uuid } } ) => ( { id , uuid , deleted: true } ) );
	},

	hideLine() {
		document.getElementById( "news" ).hidden = true;
	},

	// Docs and groups that a page listens to.

	VERBS: { "channels.open": "enter" , "channels.close": "exit" , "channels.send": "send" },

	// answer gives the envelope for a request of the page.
	async answer( page , { verb , input } ) {
		const live = page.main ? page.live : this;
		try {
			return { status: 200 , request_id: Transport.newId() , result: await live[ this.VERBS[ verb ] ]( page , Fields.isObject( input ) ? input : {} ) };
		} catch ( error ) {
			return Docs.failed( page , error , true );
		}
	},

	// ready waits until there is a stream.
	async ready( page ) {
		const end = Date.now() + this.WAIT;
		while ( !this.id ) {
			if ( page !== this.page || Date.now() >= end ) throw new HostError( 503 , { code: "unreachable" , message: "The host cannot be reached." , source: "browser" } );
			await new Promise( ( resolve ) => {
				this.waiting.push( resolve );
				setTimeout( resolve , end - Date.now() );
			});
		}
		return this.id;
	},

	async join( page , place ) {
		const { target , here } = place;
		return Docs.ask( page , "live.join" , { stream: await this.ready( page ) , ...target , ...here > 0 && { here: true } } );
	},

	async enter( page , input ) {
		const here = input.here === true;
		if ( here && page.link ) throw Docs.failure( 403 , "not_allowed" , "A link cannot be used for that." );
		let target;
		if ( ( input.group ?? null ) !== null ) target = { group: Docs.text( input , "group" ) };
		else target = { collection: Docs.collection( page , input ).name , doc: Docs.checkId( Docs.text( input , "id" ) , "id" ) };
		const { place: id } = await this.join( page , { target , here: here ? 1 : 0 } );
		// `count` is how often the page asked for it, and `here` how often to know who is there.
		const place = this.places.get( id ) ?? { id , target , count: 0 , here: 0 , number: 0 , seen: new Map() , key: undefined };
		place.count++;
		if ( here ) place.here++;
		this.places.set( id , place );
		const accounts = this.early.get( id );
		this.early.delete( id );
		if ( here && accounts ) await this.whoIsHere( page , { place: id , accounts } );
		return { place: id , people: place.who ?? null };
	},

	async exit( page , input ) {
		const place = this.places.get( input.place );
		if ( !place ) return {};
		place.count--;
		if ( input.here === true ) place.here--;
		if ( place.count <= 0 ) await this.leave( place.id );
		return {};
	},

	async leave( id ) {
		this.places.delete( id );
		this.early.delete( id );
		if ( this.id && this.page ) await Docs.ask( this.page , "live.leave" , { stream: this.id , place: id } ).catch( ( error ) => console.debug( error ) );
	},

	// left is for one that the account cannot read any more.
	left( page , { place , id = place } ) {
		if ( this.places.delete( id ) ) this.tell( page , { event: "left" , place: id } );
	},

	pulse() {
		for ( const live of this.besides ) live.pulse();
		if ( !this.id || !this.page ) return;
		for ( const place of this.places.values() ) if ( place.here > 0 ) this.join( this.page , place ).catch( ( error ) => console.debug( error ) );
	},

	async whoIsHere( page , { place: id , accounts } ) {
		const place = this.places.get( id );
		if ( !place ) return this.early.set( id , accounts );
		const found = await Sharing.names( { me: page.me.id , ask: ( verb , input ) => Docs.ask( page , verb , input ) } , accounts );
		place.who = accounts.map( ( account ) => ( { account , name: account === page.me.id ? page.me.name : Sharing.nameOf( found , account ) } ) );
		this.tellWho( page , place );
	},

	tellWho( page , { id , who } ) {
		this.tell( page , { event: "here" , place: id , people: who } );
	},

	// Messages.

	// keyOf gives what messages to a place are sealed with. It is null for what the host can read.
	async keyOf( page , place , isFresh = false ) {
		if ( place.key !== undefined && !isFresh ) return place.key;
		const { group , collection: name , doc: id } = place.target;
		if ( group ) {
			const { lists , ask } = await Sharing.open( page );
			await lists.load( ask , [ { id: group } ] , isFresh );
			const list = lists.newest( group );
			if ( !list ) throw Docs.failure( 404 , "not_found" , "There is no such group." );
			const isHosts = lists.isHosts( group );
			place.key = isHosts ? null : Crypt.subkey( lists.secret( group , list.secret.number ) , "list.channel" );
			place.secret = isHosts ? undefined : list.secret.number;
			return place.key;
		}
		const collection = Docs.collection( page , { collection: name } );
		const copy = Docs.copy( page , collection );
		if ( await Docs.isPlain( page , collection ) && !copy.hasSealed ) return place.key = null;
		await Docs.fetch( page , collection , [ id ] );
		const doc = copy.find( id );
		if ( !doc ) throw Docs.noDoc();
		if ( !doc.item.sealed ) return place.key = null;
		const key = copy.keyOf( doc.item );
		place.key = Crypt.subkey( key , "doc.channel" );
		Crypt.wipe( key );
		return place.key;
	},

	// whoOf stands for a sender in what is sealed. Somebody with a link cannot tell from it who
	// that is.
	whoOf( account , from ) {
		return Crypt.shortHash( `${account} ${from}` );
	},

	async send( page , input ) {
		const place = this.places.get( input.place );
		if ( !place ) throw Docs.failure( 404 , "not_found" , "This channel is closed." );
		if ( page.link ) throw Docs.failure( 403 , "read_only" , "Somebody with a link can change nothing here." );
		const kind = Docs.text( input , "kind" );
		const { from } = this;
		const text = JSON.stringify( { at: Date.now() , who: this.whoOf( page.me.id , from ) , kind , data: input.data ?? null } );
		const bytes = Crypt.utf8( text );
		if ( bytes.length > this.MOST ) throw Docs.failure( 413 , "too_big" , `A message can have ${this.MOST} bytes at most.` , { limit: this.MOST } );
		for ( let isFresh = false; ; isFresh = true ) {
			const key = await this.keyOf( page , place , isFresh );
			if ( key && place.target.group ) await Sharing.proven( await Sharing.open( page ) , place.target.group );
			// None is used twice, also if this one does not arrive.
			const number = ++place.number;
			const message = key ? Crypt.base64( Crypt.seal( key , "channel.message" , [ place.id , from , number ] , bytes ) ) : text;
			try {
				await Docs.ask( page , "channels.send" , { stream: await this.ready( page ) , ...place.target , secret: place.secret , from , number , message } );
				return {};
			} catch ( error ) {
				// The group has a newer secret, which not everybody of before has.
				if ( error.code !== "changed" || isFresh ) throw error;
			}
		}
	},

	async message( page , { place: id , by = null , from , number , message } ) {
		const place = this.places.get( id );
		// Anybody there can write any `from`, so it counts only together with who it is.
		const sender = `${by} ${from}`;
		if ( !place || number <= ( place.seen.get( sender ) ?? 0 ) ) return;
		const read = async ( isFresh ) => {
			const key = await this.keyOf( page , place , isFresh );
			const bytes = key && Crypt.open( key , "channel.message" , [ id , from , number ] , Crypt.fromBase64( message ) );
			return JSON.parse( key ? new TextDecoder().decode( bytes ) : message );
		};
		let said;
		try { said = await read( false ); } catch {
			// The doc or the group can have a new key.
			try { said = await read( true ); } catch ( error ) { return console.debug( error ); }
		}
		const isWho = by === null ? Boolean( page.link ) : said.who === this.whoOf( by , from );
		if ( !isWho || !( Math.abs( Date.now() - said.at ) <= this.OLD ) ) return;
		place.seen.set( sender , number );
		this.tell( page , { event: "message" , place: id , kind: said.kind , data: said.data , by , from } );
	},
};
