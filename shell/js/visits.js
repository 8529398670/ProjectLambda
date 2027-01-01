// The page of an app for somebody who has a link and no account. Nothing here uses who is signed
// in in this browser, and nothing of what the link shows is kept.
class Visited extends Copy {
	constructor( id , page ) {
		super( id , page.instance.id , page.me.id );
		this.page = page;
		// Whoever made the link decides what it shows, so there is nothing else to look up.
		this.lists = { load: async () => {} , openMerged: async () => {} , newest: () => null , rights: () => ( { can: "read" , manages: false } ) };
		// The number of the newest secret that a doc needed, and when it was asked for.
		Object.assign( this , { needed: 0 , askedAt: -Infinity } );
	}

	async load() {}

	// open asks for the newer secrets of the list, if a doc needs them. Until a browser of
	// somebody who manages the list has sealed them for the link, the doc is left out.
	async open() {
		const { link } = this.page;
		if ( this.needed <= link.newest || performance.now() - this.askedAt < Visits.ASK_AGAIN ) return;
		this.askedAt = performance.now();
		await Page.renew( this.page , this.page.key );
	}

	async openLists( items ) {
		for ( const { list , sealed } of items ) if ( list && sealed ) this.needed = Math.max( this.needed , list.secret );
		await this.open();
	}

	// isSigned cannot ask who signed something, because the host names nobody to a visitor. What
	// opens was sealed by somebody who has the key, and what does not is left out.
	async isSigned( { list } ) {
		return list?.id === this.page.link.list;
	}

	mayFollow() {
		return true;
	}

	goodOf() {
		return null;
	}

	keyOf( { uuid , sealed , list } ) {
		const key = this.page.link.keys.get( `${list.secret} ${this.id}` );
		if ( !key ) throw new CannotOpen();
		return Crypt.open( key , "doc.key.list" , [ this.id , uuid , list.id , list.secret ] , Crypt.fromBase64( sealed.key ) );
	}

	saveNew() {}

	save() {}
}

const Visits = {
	// Where a link is: the address of a page, and after that the kind and the ID.
	PLACE: /^(.*)\/_(view|send)\/([\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12})$/,
	// How often the newer secrets of a list are asked for, in milliseconds.
	ASK_AGAIN: 5000,

	// What a page can use, besides its own window.
	VERBS: {
		view: new Set( [ "docs.get" , "docs.list" , "docs.query" , "files.get" , "files.list" , "host.describe" ] ),
		send: new Set( [ "entries.add" , "host.describe" ] ),
	},
	WINDOW: new Set( [ "page.say" , "page.ask" , "page.ask_text" , "page.save_file" , "page.announce" , "page.bar" , "page.back" , "page.forward" , "page.shortcuts" , "page.listen" , "channels.open" , "channels.close" ] ),
	// Those that would change something, for which the answer says so.
	READS: new Set( [ "docs.trash" , "docs.copies" , "docs.access" , "files.trash" , "groups.list" , "groups.members" , "people.find" , "people.me" , "links.list" , "boxes.list" , "entries.list" , "lambdas.status" , "lambdas.result" , "lambdas.jobs" , "lambdas.log" , "lambdas.follow" ] ),

	// The link that this tab was opened with: { tail , path , kind , id , secret , rest , host }.
	here: null,

	// read gives the link that an address is, or null. The parts after the # never go to the host
	// but the first, which the host knows by its hash.
	read( { pathname , hash } ) {
		const [ , path , kind , id ] = this.PLACE.exec( pathname ) ?? [];
		if ( !id ) return null;
		const [ secret = "" , rest = "" , host = "" ] = hash.slice( 1 ).split( "." );
		return { path: path || "/" , kind , id , secret , rest , host , tail: `/_${kind}/${id}${hash}` };
	},

	// is says whether an address is one of a link. No view of a page can look like that.
	is( path ) {
		return this.PLACE.test( path );
	},

	// path gives the address of the page that is open, without the link.
	path() {
		return this.here ? this.read( location )?.path ?? "/" : location.pathname;
	},

	// hash gives the part of the address that this tab was opened with.
	hash() {
		return this.here.tail.slice( this.here.tail.indexOf( "#" ) );
	},

	// whole gives a path as it stands in the address bar.
	whole( path ) {
		return this.here ? path.replace( /\/$/ , "" ) + this.here.tail : path;
	},

	// Opening one.

	async open( link , isLate ) {
		// A tab is either for a link or for whoever is signed in.
		if ( !this.here && Transport.isOpen() ) return location.reload();
		this.here = link;
		document.body.classList.add( "is-visit" );
		const isWhole = [ link.secret , link.rest , link.host ].every( ( part ) => /^[\w-]+$/.test( part ) );
		if ( !isWhole ) return this.showEnded();
		Transport.signNothing();
		Transport.expect( link.host );
		const envelope = await this.ask( link );
		if ( isLate() ) return undefined;
		if ( envelope.error?.code === "not_found" ) return this.showEnded();
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		const opened = envelope.result;
		// It opens here or nowhere. The key in the address goes to no other one, whatever the host says.
		try { opened.link = this.openKeys( link , opened.link ); } catch ( error ) {
			// A part of the address is missing, or it is of another link.
			console.error( error );
			return this.showEnded();
		}
		Bar.show( opened.app.name );
		Screen.show( "page" );
		document.title = opened.app.name;
		return Page.show( { ...opened , askKey: () => this.again( opened ) } );
	},

	ask( { path , id , secret } ) {
		return Transport.ask( { verb: "links.open" , input: { path , id , secret } } );
	},

	// again gets the next key, and the newer secrets of the list with it.
	async again( opened ) {
		const envelope = await this.ask( { ...this.here , path: this.path() } );
		if ( envelope.error?.code === "not_found" && Page.current?.link ) {
			Page.close();
			this.showEnded();
		}
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		// The app has another page at this address now.
		if ( envelope.result.piece !== opened.piece ) location.reload();
		Object.assign( opened.link , this.openKeys( this.here , envelope.result.link ) );
		return envelope.result;
	},

	// openKeys gives what a page goes by. The key in the address has to be the one that the link
	// was made with.
	openKeys( { id , rest } , { kind , ends , lambdas , list , collections = [] , public: publicKey , keys , box } ) {
		if ( kind === "send" ) {
			const key = Crypt.fromBase64( box.public );
			if ( Crypt.fingerprint( key ) !== rest ) throw new CannotOpen();
			const over = [ ends , box.ends ].filter( Boolean ).sort( ( one , other ) => Date.parse( one ) - Date.parse( other ) );
			return { kind , ends: over[ 0 ] ?? null , lambdas: false , box: box.id , key };
		}
		const pair = Crypt.boxPair( Crypt.fromBase64( rest ) );
		if ( Crypt.base64( pair.publicKey ) !== publicKey ) throw new CannotOpen();
		const [ opened , size ] = [ new Map() , 32 * collections.length ];
		let newest = 0;
		for ( const { from , to , key } of keys ) {
			const all = Crypt.openBox( pair , "link.keys" , [ id , from , to ] , Crypt.fromBase64( key ) );
			if ( all.length !== size * ( to - from + 1 ) ) throw new CannotOpen();
			for ( let number = from; number <= to; number++ ) {
				for ( const [ at , collection ] of collections.entries() ) {
					const start = size * ( number - from ) + 32 * at;
					opened.set( `${number} ${collection}` , all.slice( start , start + 32 ) );
				}
			}
			newest = Math.max( newest , to );
			Crypt.wipe( all );
		}
		Crypt.wipe( pair.privateKey );
		return { kind , ends , lambdas , list , keys: opened , newest };
	},

	showEnded() {
		document.getElementById( "bar" ).hidden = true;
		Screen.show( "link" );
	},

	// For the page.

	// show gives what a page may know of its link.
	show( { link } ) {
		return link ? { kind: link.kind , ends: link.ends , lambdas: link.lambdas , box: link.box ?? null } : null;
	},

	// refuse gives the envelope for what a link is not for.
	refuse( { link } , verb ) {
		if ( !link || this.WINDOW.has( verb ) || this.VERBS[ link.kind ].has( verb ) || link.lambdas && verb === "lambdas.call" ) return null;
		if ( verb.startsWith( "page." ) ) return { status: 200 , request_id: Transport.newId() , result: { done: false } };
		if ( this.READS.has( verb ) ) return Transport.failed( 403 , "not_allowed" , "A link cannot be used for that." );
		return Transport.failed( 403 , "read_only" , "Somebody with a link can change nothing here." );
	},
};
