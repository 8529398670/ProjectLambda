// The start of everything: finds out who is here, and shows what the address
// asks for.
const Shell = {
	// Counts what was opened, so that a slow answer for an address that was left
	// since then changes nothing.
	turn: 0,

	async start() {
		// Nothing is sent before the checks of what seals it.
		await Promise.all( [ Crypt.start() , Text.load() ] );
		if ( Crypt.trouble ) return this.showTrouble();
		await Device.forgetUnproved().catch( ( error ) => console.error( error ) );
		SignIn.start();
		Recovery.start();
		Passkey.start();
		Setup.start();
		Account.start();
		Frame.start();
		Ask.start();
		// A second link opened in the same tab changes only the part after #, and
		// the browser does not load the page again for that.
		addEventListener( "hashchange" , () => { if ( location.pathname === "/_host/sign-in" ) this.open(); } );
		addEventListener( "popstate" , () => { if ( !location.hash && !Page.moveTo( location.pathname ) ) this.open(); } );
		document.addEventListener( "click" , ( event ) => this.follow( event ) );
		await this.open();
	},

	// showTrouble says why this browser cannot seal or open anything.
	showTrouble() {
		const text = { old_browser: "crypt.old_browser" , broken: "crypt.broken" }[ Crypt.trouble ];
		const box = document.getElementById( "crypt-problem" );
		box.textContent = Text.get( text );
		box.hidden = false;
	},

	// follow opens the shell's own links without loading the shell again. With a
	// key held, the browser does what it always does.
	follow( event ) {
		const link = event.target.closest( "a[href]" );
		if ( !link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey ) return;
		event.preventDefault();
		if ( link.pathname !== location.pathname ) history.pushState( null , "" , link.pathname );
		this.open();
	},

	async open() {
		const turn = ++this.turn;
		const isLate = () => turn !== this.turn;
		Page.close();
		Screen.clear();
		try { await this.route( location.pathname , isLate ); } catch ( error ) { if ( !isLate() ) Screen.explain( error ); }
	},

	async route( path , isLate ) {
		if ( path === "/_host/sign-in" ) {
			const found = SignIn.fromAddress();
			if ( found ) return SignIn.open( found );
		}
		if ( path !== "/" && !path.startsWith( "/_host/" ) ) return this.openPage( path , isLate );

		// Both at once, because home needs both.
		const apps = path === "/" ? Transport.send( "apps.list" ) : null;
		apps?.catch( () => {} );
		if ( !await this.findOut( path , isLate ) ) return;
		if ( path === "/_host/setup" || path === "/_host/sign-in" ) return location.replace( "/" );
		if ( path === "/_host/account" ) return this.showAccount( isLate );
		if ( !apps ) return Screen.show( "nothing" );
		const { items } = await apps;
		if ( isLate() ) return;
		Home.show( items );
		await Owner.open();
		if ( !isLate() ) document.getElementById( "home-closed" ).hidden = Owner.isOpen;
	},

	async showAccount( isLate ) {
		Screen.show( "account" );
		// Devices can be ended even if this one cannot open docs.
		try {
			await Owner.open();
			if ( !isLate() ) Account.showOwner();
		} finally {
			if ( !isLate() ) await Devices.show();
		}
	},

	async openPage( path , isLate ) {
		const envelope = await Page.ask( path );
		if ( isLate() ) return;
		if ( !envelope.error ) {
			const opened = envelope.result;
			this.showBar( opened.me.name , opened.app.name );
			Screen.show( "page" );
			document.title = opened.app.name;
			Page.show( opened );
			// The page does not wait for it, and works without.
			Owner.open().catch( ( error ) => console.error( error ) );
			return;
		}
		if ( !this.isRefusal( envelope.error.code ) ) throw new HostError( envelope.status , envelope.error );
		if ( await this.findOut( path , isLate ) ) Screen.show( "nothing" );
	},

	// isRefusal says whether an error of session.open_page means that this person
	// cannot open the page, and not that something broke.
	isRefusal( code ) {
		return [ "not_found" , "not_signed_in" , "not_set_up" ].includes( code );
	},

	// findOut asks who is signed in. If nobody is, or the host is not set up, it
	// shows that and gives false.
	async findOut( path , isLate ) {
		let me;
		try {
			me = await Transport.send( "session.me" );
		} catch ( error ) {
			if ( isLate() ) return false;
			const screen = { not_set_up: "not-set-up" , not_signed_in: "signed-out" }[ error.code ];
			if ( !screen ) throw error;
			document.getElementById( "bar" ).hidden = true;
			if ( screen === "signed-out" ) SignIn.showSignedOut(); else Screen.show( screen );
			return false;
		}
		if ( isLate() ) return false;
		Transport.csrf = me.csrf;
		if ( !me.setup_done ) {
			if ( path === "/_host/setup" ) Setup.show(); else location.replace( "/_host/setup" );
			return false;
		}
		this.showBar( me.name , "" );
		return true;
	},

	showBar( person , app ) {
		document.getElementById( "bar-name" ).textContent = person || Text.get( "nav.account" );
		document.getElementById( "bar-app" ).textContent = app;
		document.getElementById( "bar" ).hidden = false;
	},
};

Shell.start().catch( ( error ) => {
	// Without the texts there is nothing to say it with but this.
	console.error( error );
	const box = document.getElementById( "problem" );
	box.textContent = "The host cannot be reached. Load the page again.";
	box.hidden = false;
} );
