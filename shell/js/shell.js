// The start of everything: finds out who is here, and shows what the address
// asks for.
const Shell = {
	// Counts what was opened, so that a slow answer for an address that was left
	// since then changes nothing.
	turn: 0,

	// The path that was opened last.
	path: null,

	// The host's own address, if this is the one of an app. Home and My account are only
	// there.
	main: "",

	// Whether the owner is here, and not somebody else.
	isOwner: false,

	// The path of the app that this host came with, if it has only that one. It is what "/" shows.
	onlyApp: null,

	async start() {
		// Nothing is sent before the checks of what seals it.
		await Promise.all( [ Crypt.start() , Text.load() ] );
		if ( Crypt.trouble ) return this.showTrouble();
		await Device.forgetUnproved().catch( ( error ) => console.error( error ) );
		SignIn.start();
		Second.start();
		Recovery.start();
		Passkey.start();
		Pass.start();
		Setup.start();
		Joining.start();
		Account.start();
		Home.start();
		Frame.start();
		Ask.start();
		Screen.start();
		document.getElementById( "again" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.open() ) );
		Press.start();
		Bar.start();
		Undo.start();
		Past.start();
		Live.start();
		Waiting.start();
		SavedPages.start();
		Removed.start();
		Exports.start();
		Connectors.start();
		Bell.start();
		HomeScreen.start();
		SharingPanel.start();
		Maintenance.start();
		Reports.start();
		Shortcuts.start();
		Uses.start();
		Awake.start();
		Place.start();
		addEventListener( "hashchange" , () => this.beginAnew() );
		addEventListener( "popstate" , () => this.arrive() );
		// The browser asks in its own words, and only if something would be lost.
		addEventListener( "beforeunload" , ( event ) => {
			if ( Manage.isChanged() || Docs.writing > 0 || Waiting.isAtRisk() || Frame.hasUnsaved ) {
				event.preventDefault();
				event.returnValue = "";
			}
		});
		document.addEventListener( "click" , ( event ) => this.follow( event ) );
		// Somebody else can have signed in with another tab.
		document.addEventListener( "visibilitychange" , () => { if ( !document.hidden ) Device.read().catch( ( error ) => console.warn( error ) ); } );
		await this.openFromOutside();
	},

	// beginAnew is for another link in the same tab. That changes only the part after #, and the browser
	// does not load the page again for it. It has to be, so that nothing is left of the link or the
	// person before.
	beginAnew() {
		if ( ![ "/_host/sign-in" , "/_host/join" , "/_host/pass" , AllowClient.PATH , Services.PATH ].includes( location.pathname ) ) return;
		// The same invite again goes on with what was sent.
		if ( Joining.isSent( SignIn.read( location.hash ) ) ) return this.openFromOutside();
		location.reload();
	},

	// openFromOutside is for an address that a link or a page led to.
	async openFromOutside() {
		await this.open();
		Screen.rest();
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
		// An app with its own address, or the way back from there.
		if ( link.origin !== location.origin ) return;
		event.preventDefault();
		this.visit( link.pathname );
	},

	// visit goes to a link of the shell, after the question if something would be lost.
	async visit( path ) {
		if ( !await Manage.canLeave() ) return;
		if ( path !== location.pathname ) history.pushState( null , "" , path );
		return this.open();
	},

	// arrive is for Back and Forward. A form with changes that are not saved asks first, and
	// goes back to where it was if the answer is no.
	async arrive() {
		// Another part after the # is another link, and without one it is none.
		if ( Visits.here && location.hash !== Visits.hash() ) return location.reload();
		if ( location.hash && !Visits.here ) {
			// With another path, the browser does not say that the part after # changed.
			if ( location.pathname !== this.path ) this.beginAnew();
			return;
		}
		if ( Manage.isReturning ) return Manage.returnToForm();
		if ( Manage.isAsking ) return;
		if ( !Manage.isChanged() ) {
			if ( !Page.moveTo( Visits.path() ) ) this.open();
			return;
		}
		if ( await Manage.canLeave() ) return this.open();
		Manage.returnToForm();
	},

	async open() {
		const turn = ++this.turn;
		const isLate = () => turn !== this.turn;
		if ( Page.current && !await this.mayLeave( isLate ) || isLate() ) return;
		Page.leaving();
		// What the page is writing has the time to be sent, and the page stays until then.
		if ( Page.current && Docs.writing > 0 ) await Docs.settle();
		if ( isLate() ) return;
		Page.close();
		Waiting.leave();
		Notices.put( "asking" , "" );
		Second.forget();
		Screen.clear();
		this.path = location.pathname;
		try {
			await this.route( location.pathname , isLate );
		} catch ( error ) {
			// The host has another key. At an app's address, a new pass says which one is right.
			if ( isLate() || error.code === "other_host" && !Visits.here && await Pass.again() ) return;
			Screen.failed( error );
		}
	},

	// mayLeave lets the page save what is only in it. If that does not work, the person decides, and
	// the page stays with its address if they want to keep it.
	async mayLeave( isLate ) {
		const page = Page.current;
		if ( await this.mayLose( isLate ) ) return true;
		const path = Page.pathOf( page , page.view );
		if ( path !== Visits.path() ) history.pushState( null , "" , Visits.whole( path ) );
		return false;
	},

	// mayLose does the same for anything that ends what the page has open, such as loading it again.
	async mayLose( isLate = () => false ) {
		const page = Page.current;
		const isOver = () => isLate() || Page.current !== page;
		await Frame.save();
		if ( isOver() || !Frame.hasUnsaved ) return true;
		return await Ask.show( Text.get( "waiting.unsaved_heading" ) , Text.get( "waiting.unsaved" ) , Text.get( "waiting.unsaved_yes" ) , Text.get( "waiting.unsaved_no" ) ) || isOver();
	},

	async route( path , isLate ) {
		const link = Visits.read( location );
		if ( link ) return Visits.open( link , isLate );
		// This tab was for a link until now.
		if ( Visits.here ) return location.reload();
		if ( path === "/_host/sign-in" || path === "/_host/join" ) {
			const start = new URLSearchParams( location.hash.slice( 1 ) ).get( "start" );
			const found = SignIn.fromAddress();
			if ( start ) {
				await this.findMain();
				if ( isLate() || await HomeScreen.begin( start ) || isLate() ) return;
				history.replaceState( null , "" , "/" );
				return this.route( "/" , isLate );
			}
			if ( found ) return SignIn.open( found );
		}
		await this.findMain();
		if ( isLate() ) return;
		if ( path === "/_host/pass" ) return Pass.open( isLate );
		if ( this.main && path === "/_host/trash" ) return Manage.open( path , isLate );
		if ( path === Bell.LIST || path.startsWith( Bell.ONE ) ) {
			if ( !await this.findOut( path , isLate ) ) return;
			return path === Bell.LIST ? Manage.open( path , isLate ) : Bell.open( path.slice( Bell.ONE.length ) , isLate );
		}
		if ( this.main && path === "/_host/home-screen" ) {
			if ( await this.findOut( path , isLate ) ) await Manage.open( path , isLate );
			return;
		}
		if ( this.main && path.startsWith( "/_host/" ) ) return location.replace( "/" );
		if ( this.main || path !== "/" && !path.startsWith( "/_host/" ) ) return this.openPage( path , isLate );

		// Both at once, because home needs both.
		let given = null;
		const apps = path === "/" ? Kept.ask( "apps" , async () => given = await Transport.send( "apps.list" ) ) : null;
		apps?.catch( () => {} );
		if ( !await this.findOut( path , isLate ) ) return;
		if ( [ "/_host/setup" , "/_host/sign-in" , "/_host/join" ].includes( path ) ) return location.replace( "/" );
		if ( path === "/_host/account" ) return this.showAccount( isLate );
		if ( Manage.has( path ) ) return Manage.open( path , isLate );
		if ( path === "/" && this.onlyApp ) {
			history.replaceState( null , "" , this.onlyApp );
			return this.openPage( this.onlyApp , isLate );
		}
		if ( !apps ) return Screen.show( "nothing" );
		const found = await apps;
		if ( isLate() ) return;
		Home.show( found , this.isOwner );
		// One that was kept can be from before an account was made.
		if ( found === given ) SavedPages.only( found.accounts.map( ( { id } ) => id ) );
		await Owner.open();
		if ( isLate() ) return;
		document.getElementById( "home-closed" ).hidden = Owner.isOpen;
		HomeScreen.offer();
		if ( !Owner.isOpen ) return;
		Letting.show().catch( ( error ) => console.error( error ) );
		Carrying.keepUp().catch( ( error ) => console.error( error ) );
		Union.keepUp().catch( ( error ) => console.error( error ) );
		Linked.keepUp().catch( ( error ) => console.error( error ) );
		Mirrors.watch().catch( ( error ) => console.error( error ) );
	},

	// findMain finds out whose address this is. A browser that is signed in knows it.
	async findMain() {
		const saved = await Device.read().catch( () => null );
		this.setMain( saved ? saved.main ?? "" : await Transport.main() );
		Switch.begin();
	},

	setMain( main ) {
		this.main = main;
		// My account leads there too, but that is at the host's own address.
		document.getElementById( "bar-icon" ).hidden = !main || Device.isIcon();
		for ( const link of document.querySelectorAll( "#bar a:not( #bar-trash, #bar-bell, #bar-notices, #bar-icon ), #screen-nothing a, #pass-account" ) ) link.href = main + link.pathname;
	},

	// setOnlyApp leaves out the screens of what such a host does not have.
	setOnlyApp( slug ) {
		if ( !slug ) return;
		this.onlyApp = `/${slug}`;
		for ( const path of [ "instances" , "repos" , "sites" , "backups" ] ) document.querySelector( `#manage-nav a[href$="/_host/${path}"]` ).hidden = true;
		document.querySelector( '#manage-nav a[href$="/_host/apps"]' ).textContent = Text.get( AppList.HEADING );
	},

	// showAccount shows the screen when all of it is there. If parts came later, they would
	// push the buttons away from under a finger.
	async showAccount( isLate ) {
		try {
			await Account.showApps();
			if ( isLate() ) return;
			// Devices can be ended even if this one cannot open docs.
			try {
				await Owner.open();
				if ( Owner.isOpen && !isLate() ) await Account.showOpens().catch( ( error ) => console.error( error ) );
				if ( !isLate() ) Account.showOwner();
			} finally {
				if ( !isLate() ) await Devices.show();
			}
		} finally {
			Uses.show();
			if ( !isLate() ) Screen.show( "account" );
		}
	},

	async openPage( path , isLate ) {
		const { wanted } = Page;
		Page.wanted = null;
		let opened;
		try {
			opened = await Kept.orElse( async () => {
				const { status , error , result } = await Page.ask( path );
				if ( error ) throw new HostError( status , error );
				return result;
			} , () => SavedPages.find( path ) );
		} catch ( error ) {
			if ( isLate() ) return;
			if ( error instanceof HostError && Away.isAway && Away.isLost( error ) && !Away.isUpdating && await Store.lock() ) throw new HostError( 0 , { code: "not_kept" , message: Text.get( "errors.not_kept" ) , source: "browser" } );
			if ( Maintenance.heard( error ) && Maintenance.isClosed ) {
				Maintenance.show();
				return Bell.ask();
			}
			if ( !( error instanceof HostError ) || !this.isRefusal( error.code ) ) throw error;
			if ( error.code === "not_found" ) SavedPages.refused( path );
			if ( await this.findOut( path , isLate ) ) Asking.show();
			return;
		}
		if ( isLate() ) return;
		// The app has its own address, and opens only there.
		if ( opened.address ) {
			const [ , slug ] = path.split( "/" );
			if ( await Waiting.mayGo( ( entry ) => entry.path.split( "/" )[ 1 ] === slug ) ) return location.replace( opened.address );
			return this.showWaiting( isLate );
		}
		Device.shows( opened.person );
		this.showBar( opened.me.name , opened.app.name , opened.is_guest ? opened.instance.name : "" );
		Screen.show( "page" );
		document.title = opened.app.name;
		Page.show( opened , wanted );
		if ( !opened.keptHere ) SavedPages.keep( opened );
		// The page does not wait for it, and works without.
		if ( !this.main ) Owner.open().catch( ( error ) => console.error( error ) );
	},

	// showWaiting shows what waits here for an app that has an address of its own now.
	async showWaiting( isLate ) {
		if ( isLate() ) return;
		history.replaceState( null , "" , "/_host/account" );
		await this.route( "/_host/account" , isLate );
		if ( !isLate() ) WaitingPanel.open();
	},

	// isRefusal says whether an error of session.open_page means that this person
	// cannot open the page, and not that something broke.
	isRefusal( code ) {
		return [ "not_found" , "not_signed_in" , "not_set_up" , "no_second" ].includes( code );
	},

	// findOut asks who is signed in. If nobody is, or the host is not set up, it
	// shows that and gives false.
	async findOut( path , isLate ) {
		let me;
		try {
			me = await Kept.ask( "me" , () => Transport.me() );
		} catch ( error ) {
			if ( isLate() ) return false;
			const screen = { not_set_up: "not-set-up" , not_signed_in: "signed-out" }[ error.code ];
			if ( !screen ) throw error;
			document.getElementById( "bar" ).hidden = true;
			if ( screen === "signed-out" ) await this.showSignedOut(); else Screen.show( screen );
			return false;
		}
		if ( isLate() ) return false;
		Device.shows( me.person );
		Transport.csrf = me.csrf;
		this.isOwner = me.role === "owner";
		this.setOnlyApp( me.only_app );
		Themes.take( me.look );
		Shortcuts.take( me.look );
		if ( !me.setup_done ) {
			if ( path === "/_host/setup" ) await Setup.begin(); else location.replace( "/_host/setup" );
			return false;
		}
		// What was kept is from before.
		if ( !Away.isAway ) NotesBar.take( me );
		if ( Maintenance.isClosed ) {
			Maintenance.show();
			return false;
		}
		if ( me.starts_over ) {
			await Setup.askToStartOver( me.starts_over );
			return false;
		}
		if ( me.restored && !await Device.allow( me.restored ) ) throw new HostError( 409 , Page.refused().error );
		if ( isLate() ) return false;
		if ( me.needs_second ) {
			// It is set up at the host's own address, and not at the one of an app.
			if ( this.main ) location.replace( `${this.main}/` ); else await Second.require();
			return false;
		}
		if ( me.needs_keys ) {
			Setup.showKeys();
			return false;
		}
		this.showBar( me.name , "" );
		return true;
	},

	async showSignedOut() {
		// It shows a screen of its own.
		if ( Removed.isBegun ) return;
		// The browser was closed, and somebody else can be here now.
		if ( Device.isShared ) await Owner.wipe( true );
		this.setMain( await Transport.main() );
		if ( this.main ) return Pass.begin();
		Themes.forget();
		await SignIn.showSignedOut();
	},

	showBar( person , app , instance = "" ) {
		// Whoever went out of the app is not in its past any more.
		if ( !app ) {
			Past.forget();
			Switch.leave();
		}
		document.getElementById( "bar-name" ).textContent = person;
		Bar.show( app , instance );
		Waiting.arrive( Boolean( app ) );
		// Nothing waits for the numbers. In the settings the second is a new one each time.
		Bell.ask();
		Attention.look( Manage.has( location.pathname ) );
	},
};

Shell.start().catch( ( error ) => {
	// Without the texts there is nothing to say it with but this.
	console.error( error );
	const box = document.getElementById( "problem" );
	box.textContent = "The host cannot be reached. Load the page again.";
	box.hidden = false;
});
