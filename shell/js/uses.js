// What a page can ask this browser for, such as the camera. A browser remembers a yes for the whole
// address, and so for every app there. So the shell asks for each app, and remembers the answer here.
const Uses = {
	KEPT: "host-uses",
	// What each verb needs to be listed under `browser`. The first one that is listed counts.
	NEEDS: {
		"camera.photo": [ "camera" ],
		"camera.video": [ "camera" ],
		"camera.code": [ "camera" ],
		"sound.record": [ "microphone" ],
		"place.once": [ "location" , "follow_location" ],
		"place.follow": [ "follow_location" ],
		"awake.on": [ "keep_awake" ],
		"awake.off": [ "keep_awake" ],
		"screen.full": [],
		"screen.part": [],
	},
	// Nobody is asked about these. They show nothing of a person, and leave nothing behind.
	UNASKED: new Set( [ "keep_awake" , "clipboard" ] ),
	// What ends with the page that began it.
	ends: new Map(),
	// Whether the person took something in the panel, and nothing was asked for since.
	hasTaken: false,

	start() {
		// It was taken back in another tab.
		addEventListener( "storage" , ( { key } ) => { if ( key === this.KEPT || key === null ) this.lookAgain(); } );
		document.addEventListener( "fullscreenchange" , () => FullScreen.follow() );
		document.getElementById( "bar-place" ).addEventListener( "click" , () => Place.stop() );
	},

	has: ( verb ) => Object.hasOwn( Uses.NEEDS , verb ),

	async answer( page , { verb , input , act } , tell , signal ) {
		try {
			if ( page !== Page.current ) throw Docs.failure( 401 , "key_expired" , "This page is not open any more." );
			const needs = this.NEEDS[ verb ];
			const feature = needs.find( ( name ) => page.browser?.includes( name ) );
			if ( needs.length > 0 && !feature ) throw Docs.failure( 403 , "not_listed" , `The config.yaml of the page has to list ${needs[ 0 ]} under browser.` );
			const [ kind , what ] = verb.split( "." );
			const work = { camera: Camera , sound: Sound , place: Place , awake: Awake , screen: FullScreen }[ kind ];
			// Nothing that shows something of a person starts by itself.
			if ( !this.UNASKED.has( feature ) && verb !== "screen.part" ) {
				if ( !await this.isPressed( feature ) ) throw Docs.failure( 403 , "needs_press" , "This works only right after the person pressed something." );
				if ( feature ) await this.ask( page , feature , signal );
			}
			const result = await work[ what ]( page , Fields.isObject( input ) ? input : {} , { act , tell , signal , feature } );
			return { status: 200 , request_id: Transport.newId() , result };
		} catch ( error ) {
			// The library does not try again by itself, because the person has to press first.
			return Docs.failed( page , error , false );
		}
	},

	// isPressed says whether the person wants this now. After something was taken in the panel, the next
	// one can follow at once. After the panel was only closed, a page could open it again and again with
	// that press, so it needs one of its own.
	async isPressed( feature ) {
		const canFollow = this.hasTaken || !feature;
		this.hasTaken = false;
		return canFollow && navigator.userActivation?.isActive || await Press.wait();
	},

	// What was answered.

	get store() {
		return Device.isShared ? sessionStorage : localStorage;
	},

	read() {
		try {
			const all = JSON.parse( this.store.getItem( this.KEPT ) );
			return Fields.isObject( all ) ? all : {};
		} catch { return {}; }
	},

	write( all ) {
		try { this.store.setItem( this.KEPT , JSON.stringify( all ) ); } catch ( error ) { console.warn( "This browser does not remember the answer:" , error ); }
	},

	keyOf: ( page ) => `${page.me?.id ?? "link"} ${page.app.id}`,

	// said gives true or false, and undefined if nobody was asked.
	said( page , feature ) {
		return this.read()[ this.keyOf( page ) ]?.said?.[ feature ];
	},

	// ask waits for a yes for this app. A no is remembered as well, until it is taken back in My account.
	async ask( page , feature , signal ) {
		const said = this.said( page , feature );
		if ( said === true ) return;
		const refused = () => Docs.failure( 403 , "refused" , "The person does not want this." );
		if ( said === false ) throw refused();
		const isWanted = () => page === Page.current && !page.isLeaving;
		const answer = await Ask.show( Text.get( "uses.ask_heading" , { app: page.app.name } ) , Text.get( `uses.ask_${feature}` , { app: page.app.name } ) , Text.get( "uses.allow" ) , Text.get( "uses.refuse" ) , { isWanted , by: page , signal } );
		if ( answer === null ) throw refused();
		const all = this.read();
		const key = this.keyOf( page );
		all[ key ] = { app: page.app.name , said: { ...all[ key ]?.said , [ feature ]: answer } };
		this.write( all );
		if ( !answer ) throw refused();
	},

	// allowOf gives what the frame of a page gets. Browsers give the camera and the microphone to no
	// frame that is locked in, so the panel does all of that.
	allowOf: ( page ) => page.browser?.includes( "clipboard" ) ? "clipboard-write" : "",

	// What goes on.

	// hold remembers how something ends that goes on by itself.
	hold( page , name , end ) {
		this.ends.set( name , { page , end } );
	},

	release( name ) {
		this.ends.delete( name );
	},

	// end is for when a page is loaded again or closed.
	end() {
		const all = [ ...this.ends.values() ];
		this.ends.clear();
		for ( const { end } of all ) end();
	},

	lookAgain() {
		if ( Place.page && !Place.features.some( ( feature ) => this.said( Place.page , feature ) === true ) ) Place.stop();
	},

	// My account.

	show() {
		const all = this.read();
		const rows = Object.entries( all ).flatMap( ( [ key , { app , said } ] ) => Object.entries( said ).map( ( [ feature , isYes ] ) => {
			const back = Build.button( Text.get( "uses.take_back" ) , () => {
				const now = this.read();
				delete now[ key ]?.said?.[ feature ];
				if ( Object.keys( now[ key ]?.said ?? {} ).length === 0 ) delete now[ key ];
				this.write( now );
				this.lookAgain();
				this.show();
				Screen.announce( Text.get( "uses.taken_back" ) );
			});
			back.setAttribute( "aria-label" , Text.get( "uses.take_back_what" , { app , what: Text.get( `uses.${feature}` ) } ) );
			return Build.row( { icon: Uses.ICONS[ feature ] , name: app , details: [ Text.get( `uses.${feature}` ) , Text.get( isYes ? "uses.is_allowed" : "uses.is_refused" ) ] , buttons: [ back ] } );
		}));
		document.getElementById( "uses-list" ).replaceChildren( Build.rows( rows , "" ) );
		document.getElementById( "account-uses" ).hidden = rows.length === 0;
	},

	ICONS: { camera: "camera" , microphone: "mic" , location: "geo-alt" , follow_location: "geo-alt" },
};

const FullScreen = {
	async full( page ) {
		Bar.hide( true );
		Uses.hold( page , "screen" , () => this.part() );
		const root = document.documentElement;
		// An iPhone has this only for videos. The bar is gone there all the same.
		if ( !root.requestFullscreen ) return { whole: false };
		try {
			await root.requestFullscreen();
			return { whole: true };
		} catch { return { whole: false }; }
	},

	async part() {
		Uses.release( "screen" );
		Bar.hide( false );
		if ( document.fullscreenElement === document.documentElement ) await document.exitFullscreen().catch( () => {} );
		return {};
	},

	// follow is for when somebody left it with the browser's own keys.
	follow() {
		if ( !document.fullscreenElement && Uses.ends.has( "screen" ) ) this.part();
	},
};
