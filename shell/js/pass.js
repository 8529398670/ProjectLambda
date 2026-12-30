// Getting in at an app's own address without signing in again. The browser goes to the
// host's own address, where it is signed in, and comes back with a pass. Only the browser
// that asked for a pass can open it, and it takes none that it did not ask for.
const Pass = {
	// How long the keys that wait for a pass are kept. The person may have to sign in first.
	LASTS: 10 * 60 * 1000,

	// Whether this opening went for a pass already. A second time needs a press of the
	// button, so a browser that keeps nothing does not go in circles.
	isTried: false,

	// What an app's address asks for, at the host's own.
	asked: null,

	start() {
		const button = document.getElementById( "pass-button" );
		button.addEventListener( "click" , () => Screen.busy( button , () => this.go() ) );
		const held = document.getElementById( "held-go" );
		held.addEventListener( "click" , () => Screen.busy( held , async () => {
			if ( this.held && await Shell.mayLose() ) await this.held?.();
		}));
	},

	// hold leaves a page as it is although it needs new keys, because something in it is not saved. The
	// person can still copy that, and `leave` goes on once they press.
	held: null,

	hold( leave ) {
		this.held = leave;
		document.getElementById( "held" ).hidden = false;
	},

	release() {
		this.held = null;
		document.getElementById( "held" ).hidden = true;
	},

	// open goes on with what the address says, and takes it out of there.
	async open( isLate ) {
		const parts = new URLSearchParams( location.hash.slice( 1 ) );
		if ( location.hash ) history.replaceState( null , "" , location.pathname );
		if ( parts.has( "pass" ) ) return this.take( parts.get( "pass" ) , parts.get( "app" ) );
		if ( parts.has( "app" ) ) this.asked = Object.fromEntries( parts );
		if ( !this.asked ) return location.replace( "/" );
		return this.give( isLate );
	},

	// At the app's address.

	// begin is for a browser that is not signed in here. What an earlier session left goes.
	async begin() {
		try {
			// Its docs go while there is still a key to know which revisions there were.
			await Docs.leave();
			await Device.forgetSession();
			// The other address would open beside the icon, with a sign-in of its own.
			if ( Device.isIcon() ) return this.show( "icon" );
			if ( !this.isTried ) return await this.go();
		} catch ( error ) {
			console.error( error );
		}
		this.show( "signed_out" );
	},

	// go asks for a pass, and comes back to the view that is open now.
	async go() {
		await this.ask( await Transport.main() );
	},

	async ask( main ) {
		this.isTried = true;
		const view = location.pathname.startsWith( "/_host/" ) ? "/" : location.pathname;
		const { box , sign , state } = await Device.preparePass( view );
		location.replace( `${main}/_host/pass#${new URLSearchParams( { app: location.origin , box , sign , state } )}` );
	},

	// again gets a pass once more if another host than the known one answers here. Nothing is
	// forgotten for that, because anyone in between can answer as another host.
	async again() {
		const saved = await Device.read().catch( () => null );
		if ( !saved?.main || this.isTried ) return false;
		await this.ask( saved.main );
		return true;
	},

	// take uses a pass that came back.
	async take( sealed , app ) {
		this.isTried = true;
		await navigator.locks.request( "lambda-pass" , async () => {
			const found = await Device.passOf( sealed , app , this.LASTS );
			history.replaceState( null , "" , found?.view ?? "/" );
			if ( found ) await this.use( found , app );
		});
		await Shell.open();
	},

	async use( { saved , device , at , pass , host , shared , app_keys } , app ) {
		// Another tab got in while this one was away. The connection here can be from before that, and the host would
		// say on it that nobody is signed in.
		if ( ( await Device.read() )?.at > at ) return this.reconnect();
		Transport.expect( host );
		const main = await Transport.main();
		let used;
		try {
			used = await Transport.send( "passes.use" , { pass , device } );
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
			return;
		}
		if ( used.app !== app ) throw Owner.wrong();
		// The host also says whether other people use this computer. Only this browser is asked, because nothing
		// that it remembers stays then.
		await Device.keepAt( saved , { host: Transport.hostKey() , main , app , by: "pass" , ...shared && { shared: true } } , app_keys?.list?.person );
		if ( await this.reconnect() && app_keys ) await AppKeys.save( used , app_keys );
	},

	// reconnect goes on with the session that this browser has now, and says whether there is one.
	async reconnect() {
		try {
			await Transport.restart();
			return true;
		} catch ( error ) {
			// The browser did not keep the cookie. The next screen says so.
			if ( error.code !== "not_signed_in" ) throw error;
			return false;
		}
	},

	// show says why the app is not open here, and what to do about it.
	show( why ) {
		const texts = {
			signed_out: [ "pass.heading" , "pass.body" ],
			closed: [ "account.closed_heading" , "pass.body_closed" ],
			renewed: [ "pass.renewed_heading" , "pass.body_renewed" ],
			link: [ "account.closed_heading" , "pass.body_link" ],
			icon: [ "pass.heading" , "pass.body_icon" ],
		}[ why ];
		const address = Shell.main.replace( /^https?:\/\// , "" );
		document.getElementById( "pass-heading" ).textContent = Text.get( texts[ 0 ] );
		document.getElementById( "pass-body" ).textContent = Text.get( texts[ 1 ] , { address } );
		document.getElementById( "pass-button" ).hidden = [ "link" , "icon" ].includes( why );
		document.getElementById( "pass-account" ).hidden = why !== "closed";
		document.getElementById( "ways-pass" ).hidden = [ "closed" , "renewed" ].includes( why );
		SignIn.showWays( "ways-pass" );
		Screen.show( "pass" );
	},

	// At the host's own address.

	// give makes the pass, once somebody is signed in, and goes back with it. That is only
	// to where the browser came from, and only if the host says that an app is there.
	async give( isLate ) {
		if ( !await Shell.findOut( "/_host/pass" , isLate ) ) return;
		const { app: address , box , sign , state } = this.asked;
		let made;
		try {
			made = await Transport.send( "session.new_pass" , { address , sign } );
		} catch ( error ) {
			if ( ![ "not_found" , "bad_input" ].includes( error.code ) ) throw error;
			this.asked = null;
			return Screen.show( "nothing" );
		}
		if ( made.address !== address ) throw Owner.wrong();
		const app_keys = await this.keysFor( made.accounts );
		const shared = ( await Device.read() )?.shared === true;
		const inside = { pass: made.pass , state , host: Crypt.fingerprint( Transport.hostKey() ) , shared , app_keys };
		let sealed;
		try {
			sealed = Crypt.sealBox( Crypt.fromBase64( box ) , "app.pass" , [ made.id , made.address ] , Crypt.utf8( JSON.stringify( inside ) ) );
		} catch ( error ) {
			console.error( error );
			this.asked = null;
			return Screen.show( "nothing" );
		}
		if ( isLate() ) return;
		if ( !await Waiting.mayGo( ( { app } ) => app.id === made.id ) ) {
			this.asked = null;
			return Shell.showWaiting( isLate );
		}
		location.replace( `${made.address}/_host/pass#${new URLSearchParams( { pass: Crypt.base64( sealed ) , app: made.id } )}` );
	},

	// keysFor gives nothing if this browser cannot open docs. The app says so there.
	async keysFor( accounts ) {
		try {
			await Owner.open();
			return Owner.isOpen ? await AppKeys.gather( accounts ) : null;
		} catch ( error ) {
			console.error( error );
			return null;
		}
	},
};
