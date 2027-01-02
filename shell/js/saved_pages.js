// The pages that this browser keeps to open them without the host. Each is one text with all of
// its files, from one version, and sealed like the docs. The service worker opens the shell
// itself, and has nothing of any page.
const SavedPages = {
	WORKER: "/_host/worker.js",
	WRAPPER: "/_host/saved/",
	// How often it is looked whether something was kept for too long, in milliseconds.
	EVERY: 30 * 60 * 1000,

	// What runs now. The next one waits for it.
	running: Promise.resolve(),
	hasAsked: false,
	// The library for kept pages, of the version that this tab runs.
	library: null,

	start() {
		Away.listeners.add( ( isAway ) => { if ( !isAway ) this.back(); } );
		setInterval( () => this.lookAgain().catch( ( error ) => console.warn( error ) ) , this.EVERY );
		// The shell itself can have come without the host.
		if ( !this.canOpen() ) return;
		Away.check();
		// The next version of the shell takes it away.
		this.readLibrary().catch( ( error ) => console.warn( error ) );
	},

	readLibrary() {
		this.library ??= fetch( Text.addressOf( "library" ) ).then( ( answer ) => {
			if ( !answer.ok ) throw new Error( `the library: ${answer.status}` );
			return answer.json();
		}).catch( ( error ) => {
			this.library = null;
			throw error;
		});
		return this.library;
	},

	// back is for when the host is there again.
	back() {
		if ( Owner.isOld ) Owner.again().catch( ( error ) => console.error( error ) );
		if ( !document.getElementById( "again" ).hidden ) Shell.open();
	},

	// isPossible says whether this browser has what it takes. Without a safe address it has not.
	isPossible() {
		return isSecureContext && "serviceWorker" in navigator && !Visits.here && !Device.isShared;
	},

	canOpen() {
		return this.isPossible() && navigator.serviceWorker.controller !== null;
	},

	async register() {
		await navigator.serviceWorker.register( this.WORKER , { scope: "/" , updateViaCache: "none" } );
	},

	// keep takes a page that the host has just opened. Nothing waits for it.
	keep( opened ) {
		if ( opened.link || !this.isPossible() ) return;
		this.inTurn( () => this.keepNow( opened ) ).catch( ( error ) => console.warn( "This browser does not keep the page:" , error ) );
	},

	inTurn( work ) {
		// Tabs take turns too, or one deletes the files that another has just got.
		const done = this.running.then( () => navigator.locks.request( "lambda-pages" , work ) );
		this.running = done.catch( () => {} );
		return done;
	},

	async keepNow( opened ) {
		if ( !await Store.lock() ) return;
		const { key: _ , key_ends: __ , files , restored: ___ , ...page } = opened;
		page.sides = ( page.sides ?? [] ).map( ( { key: _ , key_ends: __ , ...side } ) => side );
		await this.heard();
		if ( page.offline.mode === "off" ) {
			await this.end( page.instance.id );
			return;
		}
		await this.register();
		page.start = page.base + ( page.page === "/" ? "" : page.page );
		const place = `${page.me.id} ${page.start || "/"}`;
		const known = await Store.kept( "pages" , place );
		// The one before stays until all of this one is there. One that was too large still is.
		page.has_files = !( known?.version === page.version && known.has_files === false ) && await this.keepFiles( files , page.version );
		await Store.keep( "pages" , place , { ...page , at: Date.now() } );
		await this.tidy();
		await this.fit( page.offline.max_size );
		if ( this.hasAsked ) return;
		this.hasAsked = true;
		await navigator.storage.persist?.();
	},

	// keepFiles gives false for a page that is too large.
	async keepFiles( files , version ) {
		if ( await Store.kept( "page_files" , version ) ) return true;
		const answer = await fetch( `${files}?saved` );
		if ( answer.status === 404 ) return false;
		if ( !answer.ok ) throw new Error( `the files of a page: ${answer.status}` );
		await Store.keep( "page_files" , version , await answer.json() );
		return true;
	},

	// tidy leaves only the files that a page has now.
	async tidy() {
		const versions = new Set( ( await Store.list( "pages" ) ).map( ( { value } ) => value.version ) );
		for ( const version of await Store.names( "page_files" ) ) if ( !versions.has( version ) ) await Store.drop( "page_files" , version );
	},

	// find gives the page of an address, or null. The account of this tab comes first, and then
	// the one that was used last.
	async find( path ) {
		if ( !this.canOpen() ) return null;
		await this.look();
		const all = ( await this.at( path ) ).filter( ( { value } ) => value.has_files ).map( ( { value } ) => value );
		const page = all.find( ( { me } ) => me.id === Switch.id ) ?? all.sort( ( one , other ) => other.at - one.at )[ 0 ];
		const files = page && await Store.kept( "page_files" , page.version );
		if ( !files ) return null;
		let library;
		try { library = await this.readLibrary(); } catch ( error ) {
			console.warn( error );
			return null;
		}
		await Picks.take( page.me.id , page.pick );
		const html = files.html.replace( /"saved:lib\/([\w./-]+)"/g , ( _ , name ) => `"${library[ name ] ?? ""}"` );
		return { ...page , view: Page.viewAt( page , path ) , keptHere: { html , map: files.map , wasm: files.wasm === true , at: page.at } };
	},

	async at( path ) {
		return ( await Store.list( "pages" ) ).filter( ( { value } ) => Page.viewAt( value , path ) !== null );
	},

	// refused is for an address that the person cannot open any more.
	refused( path ) {
		if ( !this.isPossible() ) return;
		this.inTurn( async () => {
			for ( const { name } of await this.at( path ) ) await Store.drop( "pages" , name );
			await this.tidy();
		}).catch( ( error ) => console.warn( error ) );
	},

	// only leaves nothing of accounts that the person does not have any more.
	only( accounts ) {
		if ( !this.isPossible() ) return;
		const own = new Set( accounts );
		this.inTurn( async () => {
			for ( const kind of [ "pages" , "files" ] ) for ( const name of await Store.names( kind ) ) if ( !own.has( name.split( " " )[ 0 ] ) ) await Store.drop( kind , name );
			for ( const place of await Store.kinds() ) {
				const account = Store.accountOf( place );
				if ( !account || own.has( account ) ) continue;
				// The host says whose they are, and that can be a lie. So which revisions were there stays known.
				if ( place.endsWith( " seen" ) ) await Store.clear( place ); else await Store.lose( place );
			}
			await this.tidy();
			await this.tidyFiles();
		}).catch( ( error ) => console.warn( error ) );
	},

	// How long it is kept.

	heard() {
		return Store.keep( "answers" , "heard" , { at: Date.now() } );
	},

	// lookAgain asks the host first, because a tab where nobody does anything hears nothing of it.
	async lookAgain() {
		if ( this.isPossible() && !await Away.check() ) await this.heard();
		await this.look();
	},

	// look deletes what was kept for longer than its instance allows since the host answered last.
	// It goes by the clock of this device.
	async look() {
		if ( !this.isPossible() ) return;
		if ( !Away.isAway ) return;
		const { at } = await Store.kept( "answers" , "heard" ) ?? { at: Date.now() };
		const isOver = ( { offline } ) => at + offline.keep_for * 1000 < Date.now();
		const over = new Set( ( await Store.list( "pages" ) ).filter( ( { value } ) => isOver( value ) ).map( ( { value } ) => value.instance.id ) );
		for ( const instance of over ) await this.end( instance );
		// What is on the screen is as old, also if another tab was faster.
		const page = Page.current;
		if ( page && !page.link && page.offline?.mode !== "off" && isOver( page ) ) location.reload();
	},

	// end deletes the pages, docs and files of an instance. Changes that wait are kept elsewhere,
	// and stay.
	async end( instance ) {
		for ( const { name , value } of await Store.list( "pages" ) ) {
			if ( value.instance.id !== instance ) continue;
			for ( const { id } of value.collections ) await this.endDocs( `${id} ${value.me.id}` );
			await Store.drop( "pages" , name );
		}
		for ( const { name , value } of await Store.list( "files" ) ) if ( value.instance === instance ) await Store.drop( "files" , name );
		for ( const name of await Store.names( "answers" ) ) if ( name.startsWith( "files " ) ) await Store.drop( "answers" , name );
		await this.tidy();
		await this.tidyFiles();
	},

	async endDocs( place ) {
		await Store.clear( `${place} seen` );
		await Store.lose( place );
	},

	// tidyFiles leaves only the pieces of files that are kept.
	async tidyFiles() {
		const files = new Set( ( await Store.names( "files" ) ).map( ( name ) => name.split( " " )[ 1 ] ) );
		for ( const file of await Store.kinds( "pieces " ) ) if ( !files.has( file.split( " " )[ 1 ] ) ) await Store.clear( file );
	},

	// fit makes room if there is more than `most` bytes. What was used longest ago goes first, and
	// nothing that is open.
	async fit( most ) {
		const { usage = 0 } = await navigator.storage.estimate?.() ?? {};
		let over = usage - most;
		if ( over <= 0 ) return;
		const sizes = await Store.sizes();
		const all = [];
		for ( const { name , value } of await Store.list( "files" ) ) {
			const pieces = `pieces ${name.split( " " )[ 1 ]}`;
			all.push( { at: value.at , size: sizes.get( pieces ) ?? 0 , drop: async () => { await Store.drop( "files" , name ); await Store.clear( pieces ); } } );
		}
		const open = new Set( ( Page.current?.collections ?? [] ).map( ( { id } ) => id ) );
		for ( const { name , value } of await Store.list( "uses" ) ) {
			if ( open.has( name.split( " " )[ 0 ] ) || !sizes.has( name ) ) continue;
			all.push( { at: value.at , size: sizes.get( name ) , drop: async () => { await ( name.endsWith( " seen" ) ? Store.clear( name ) : Store.lose( name ) ); await Store.drop( "uses" , name ); } } );
		}
		for ( const { size , drop } of all.sort( ( one , other ) => one.at - other.at ) ) {
			if ( over <= 0 ) return;
			await drop();
			over -= size;
		}
	},

	// forget takes the shell out of this browser too, so that nothing opens here without the host.
	async forget() {
		if ( !( "serviceWorker" in navigator ) ) return;
		try {
			const found = await navigator.serviceWorker.getRegistration( "/" );
			await found?.unregister();
			for ( const name of await caches.keys() ) if ( name.startsWith( "lambda-shell " ) ) await caches.delete( name );
		} catch ( error ) {
			console.warn( error );
		}
	},
};
