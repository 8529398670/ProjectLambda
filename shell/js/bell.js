// The bell: what apps and the host tell the person who is here, and the number of what they have
// not read.
const Bell = {
	HEADING: "bell.heading",
	// It belongs to a person and not to the settings of the host.
	isOwn: true,

	LIST: "/_host/notices",
	// What one of them is about opens behind this, with its ID.
	ONE: "/_host/notices/",
	// How often it asks for the number, in milliseconds. While an app is in front, that also says so
	// to the host, which then sends nothing of it to the devices.
	EVERY: 30_000,
	// How much of a text the list shows, in characters.
	SHOWN: 400,

	// Whether an app may write what is in docs that only devices can read.
	// Whether apps may name what is in docs. Each browser is told that itself, because the host would read
	// the names.
	tellsNames: false,

	start() {
		setInterval( () => { if ( !document.hidden ) this.ask(); } , this.EVERY );
		addEventListener( "focus" , () => this.ask() );
		// The worker says so when somebody pressed a notification.
		navigator.serviceWorker?.addEventListener( "message" , ( { data } ) => {
			if ( typeof data?.visit === "string" && data.visit.startsWith( this.ONE ) ) Shell.visit( data.visit );
		});
		const choose = document.getElementById( "account-notices" );
		choose.addEventListener( "click" , () => Screen.busy( choose , () => this.choose() ) );
		document.addEventListener( "visibilitychange" , () => this.ask() );
	},

	// isHere says whether somebody with an account is signed in here, as far as the screen shows it.
	get isHere() {
		return !Visits.here && ( Page.current !== null || Maintenance.isShown || !document.getElementById( "bar" ).hidden );
	},

	// ask gets the number. Nothing waits for it, and without the host it stays as it is.
	async ask() {
		if ( !this.isHere || Away.isAway ) return;
		const page = Page.current;
		const looks = !document.hidden && document.hasFocus();
		try {
			const { unread , asks , tells_names , notes , maintenance } = await Transport.send( "notices.count" , page ? { app: page.app.id , looks } : {} );
			this.tellsNames = tells_names && await Firsts.of( "tells_names" , "here" ) === true;
			this.showNumber( unread );
			NotesBar.take( { notes , maintenance } );
			Maintenance.turn();
			// The screen for it is at the host's own address.
			if ( asks && !Shell.main ) this.offer();
			await PushHere.check();
		} catch ( error ) {
			console.debug( error );
		}
	},

	// offer is shown once, when an app had something for somebody and nothing could bring it.
	offer() {
		const asked = async () => {
			await Transport.send( "notices.choose" , { was_asked: true } );
			Notices.close( "bell" );
		};
		Notices.put( "bell" , Text.get( "bell.asks" ) , "bell.choose" , async () => {
			await asked();
			await this.choose();
		} , asked );
	},

	async choose() {
		await Shell.visit( this.LIST );
		if ( location.pathname === this.LIST ) await Manage.enter( () => NoticeChoices.show() );
	},

	showNumber( unread ) {
		const many = unread > 99 ? "99+" : String( unread );
		for ( const id of [ "bell-count" , "bell-count-menu" ] ) {
			const count = document.getElementById( id );
			count.textContent = many;
			count.hidden = unread === 0;
		}
		const bell = document.getElementById( "bar-bell" );
		bell.classList.toggle( "is-quiet" , unread === 0 );
		bell.setAttribute( "aria-label" , unread === 0 ? Text.get( this.HEADING ) : Text.get( "bell.unread" , { count: many } ) );
		// The icon on a home screen has the number too.
		if ( "setAppBadge" in navigator ) navigator.setAppBadge( unread ).catch( () => {} );
	},

	// open is for the address that a notification leads to. It is read then, and what it is about
	// takes its place.
	async open( id , isLate ) {
		let found;
		try { found = await this.find( id ); } catch ( error ) {
			if ( ![ "not_found" , "bad_input" ].includes( error.code ) ) throw error;
			if ( isLate() ) return;
			Manage.said = Text.get( "bell.gone" );
			found = { path: this.LIST };
		}
		if ( isLate() ) return;
		history.replaceState( null , "" , found.path );
		return Shell.route( found.path , isLate );
	},

	// find says where one leads to, and has the account that it is for open there.
	async find( id ) {
		const { path , account , app } = await Transport.send( "notices.open" , { id } );
		this.ask();
		if ( account ) {
			Switch.id = account;
			// An app at its own address asks the host for the account.
			await Transport.send( "accounts.last" , { account , app } );
		}
		return { path };
	},

	// The screen.

	async show() {
		const list = Build.make( "div" , "shell-rows" );
		const older = Build.button( Text.get( "bell.older" ) , () => add() );
		let next;
		const add = async () => {
			const found = await Transport.send( "notices.list" , { before: next } );
			next = found.next ?? undefined;
			list.append( ...found.items.map( ( one ) => this.row( one ) ) );
			older.hidden = !next;
		};
		await add();
		const isEmpty = list.childElementCount === 0;
		const read = Build.button( Text.get( "bell.read_all" ) , async () => {
			await Transport.send( "notices.read" , { all: true } );
			await this.ask();
			await Shell.open();
		});
		const buttons = [ !isEmpty && read , !Shell.main && Build.button( Text.get( "bell.choose" ) , () => Manage.enter( () => NoticeChoices.show() ) ) ];
		return [
			buttons.some( Boolean ) && Build.make( "div" , "shell-buttons mb-3" , ...buttons ),
			Build.card( "" , isEmpty ? Build.empty( Text.get( "bell.nothing" ) ) : list , older ),
		];
	},

	row( { id , title , text , instance , at , is_read } ) {
		const short = text.length > this.SHOWN ? `${[ ...text ].slice( 0 , this.SHOWN ).join( "" )}…` : text;
		return Build.row( {
			icon: is_read ? "bell" : "bell-fill",
			name: title,
			details: [ short , [ Build.time( at ) , instance , !is_read && Text.get( "bell.new" ) ].filter( Boolean ).join( " · " ) ],
			open: async () => {
				try {
					await Shell.visit( ( await this.find( id ) ).path );
				} catch ( error ) {
					if ( error.code !== "not_found" ) throw error;
					Manage.tell( Text.get( "bell.gone" ) );
				}
			},
		});
	},
};
