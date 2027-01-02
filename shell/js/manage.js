// The settings screens: what they have in common, and what needs the owner.
const Manage = {
	SCREENS: {
		"/_host/attention": () => Attention,
		"/_host/apps": () => AppList,
		"/_host/collections": () => CollectionList,
		"/_host/instances": () => InstanceList,
		"/_host/people": () => PeopleList,
		"/_host/repos": () => RepoList,
		"/_host/security": () => Security,
		"/_host/logs": () => LogList,
		"/_host/jobs": () => JobList,
		"/_host/keys": () => ApiKeys,
		"/_host/allow": () => AllowClient,
		"/_host/services": () => Services,
		"/_host/connected": () => Connected,
		"/_host/sites": () => Sites,
		"/_host/usage": () => Usage,
		"/_host/backups": () => BackupList,
		"/_host/activity": () => ActivityList,
		"/_host/notes": () => NoteList,
		"/_host/reports": () => ReportList,
		"/_host/look": () => Look,
		"/_host/trash": () => Trash,
		"/_host/notices": () => Bell,
		"/_host/home-screen": () => HomeScreen,
		"/_host/copies": () => Copies,
		"/_host/mirrors": () => Mirrors,
	},

	// What the next screen says first, such as that something was saved.
	said: "",

	// The editor on the screen, which knows if it has changes that are not saved. `entry`
	// numbers the places in the history that `enter` makes, to find the form's again.
	draft: null,
	entries: 0,
	entry: 0,
	isAsking: false,
	isReturning: false,

	has( path ) {
		return Object.hasOwn( this.SCREENS , path );
	},

	async open( path , isLate ) {
		this.draft = null;
		const screen = this.SCREENS[ path ]();
		let shown;
		try {
			shown = await screen.show();
		} catch ( error ) {
			if ( isLate() ) return;
			if ( error.code === "not_allowed" ) return Screen.show( "nothing" );
			throw error;
		}
		if ( isLate() ) return;
		this.put( Text.get( screen.HEADING ) , shown );
		for ( const link of document.querySelectorAll( "#manage-nav a" ) ) {
			if ( link.pathname === path ) link.setAttribute( "aria-current" , "page" ); else link.removeAttribute( "aria-current" );
		}
		document.getElementById( "screen-manage" ).classList.toggle( "is-own" , screen.isOwn === true );
		Screen.show( "manage" );
		document.title = Text.get( screen.HEADING );
		this.tell( this.said );
		this.said = "";
	},

	tell( text ) {
		const said = document.getElementById( "manage-said" );
		if ( text ) said.show( text ); else said.close();
	},

	put( heading , shown ) {
		document.getElementById( "manage-heading" ).textContent = heading;
		document.getElementById( "manage-body" ).replaceChildren( ...shown.filter( Boolean ) );
	},

	// enter goes into one thing of a screen. Back leads out of it again. `work` gives the
	// heading and what to show.
	async enter( work ) {
		const turn = Shell.turn;
		this.draft = null;
		const [ heading , ...shown ] = await work();
		if ( turn !== Shell.turn ) {
			this.draft = null;
			return;
		}
		history.pushState( { form: ++this.entries } , "" , location.pathname );
		this.entry = this.entries;
		this.tell( "" );
		this.put( heading , [ this.back() , ...shown ] );
		scrollTo( 0 , 0 );
		document.getElementById( "manage-heading" ).focus();
	},

	back() {
		const button = Build.button( Text.get( "manage.back" ) , () => history.back() , "btn-link shell-back" );
		button.prepend( Build.icon( "chevron-left" ) );
		return button;
	},

	// leave goes back to the list and says something there.
	leave( text , steps = 1 ) {
		this.said = text;
		this.draft = null;
		history.go( -steps );
	},

	isChanged() {
		return this.draft?.isChanged() ?? false;
	},

	// canLeave asks if what is on the screen has changes that are not saved.
	async canLeave() {
		if ( !this.isChanged() ) return true;
		this.isAsking = true;
		let isYes;
		try {
			isYes = await Ask.show( Text.get( "manage.leave_heading" ) , Text.get( "manage.leave_text" ) , Text.get( "manage.leave_yes" ) , Text.get( "manage.leave_no" ) );
		} finally {
			this.isAsking = false;
		}
		if ( isYes ) this.draft = null;
		return isYes;
	},

	// returnToForm goes forward in the history until the place of the form is there again.
	// Every step is heard as Back or Forward, and is not a change of screen.
	returnToForm() {
		if ( history.state?.form === this.entry ) {
			this.isReturning = false;
			return;
		}
		this.isReturning = true;
		// If there is nothing to go forward to, no step comes, and nothing should wait for it.
		setTimeout( () => { this.isReturning = false; } , 1000 );
		history.forward();
	},

	// goTo opens another of the screens.
	goTo( path ) {
		history.pushState( null , "" , path );
		return Shell.open();
	},
};

// The list of what needs the owner or an admin, and the number on the bar.
const Attention = {
	HEADING: "attention.heading",

	// How long the number on the bar is good for while pages are opened, in milliseconds.
	GOOD_FOR: 60_000,
	asked: -Infinity,

	// Whether the owner is here, who has more to look after than people.
	isOwner: false,

	// What an admin of an instance is told of, each about a person or an invite there.
	OF_PEOPLE: {
		invite_over: "attention.invite_over",
		left_behind: "attention.left_behind",
		place_ended: "attention.place_ended",
		place_ends: "attention.place_ends",
		storage_nearly_full: "attention.storage_nearly_full",
	},

	// What each kind says, and the screen for it.
	KINDS: {
		app: [ "attention.app" , "/_host/apps" ],
		backup_late: [ "attention.backup_late" , "/_host/backups" ],
		config: [ "attention.config" , "/_host/usage" ],
		disk: [ "attention.disk" , "/_host/usage" ],
		keys: [ "attention.keys" , "/_host/backups" ],
		lambda: [ "attention.lambda" , "/_host/logs" ],
		pick: [ "attention.pick" , "/_host/security" ],
		release: [ "attention.release" , "/_host/repos" ],
		repo: [ "attention.repo" , "/_host/repos" ],
		restore_test_failed: [ "attention.restore_test_failed" , "/_host/backups" ],
		restore_test_late: [ "attention.restore_test_late" , "/_host/backups" ],
		restore_test_slow: [ "attention.restore_test_slow" , "/_host/backups" ],
		secret: [ "attention.secret" , "/_host/repos" ],
		sender_failed: [ "attention.sender_failed" , "/_host/usage" ],
		senders: [ "attention.senders" , "/_host/usage" ],
		site_problem: [ "attention.site_problem" , "/_host/sites" ],
		site_waits: [ "attention.site_waits" , "/_host/sites" ],
		slow: [ "attention.slow" , "/_host/logs" ],
		update_failed: [ "attention.update_failed" , "/_host/logs" ],
	},

	async show() {
		const { host , people , asks } = await this.ask();
		const { items , later } = host ?? { items: [] , later: 0 };
		const rows = items.filter( ( { kind } ) => Object.hasOwn( this.KINDS , kind ) ).map( ( { kind , name , reason } ) => {
			const [ text , path ] = this.KINDS[ kind ];
			const open = Build.button( Text.get( "attention.open" ) , () => {
				if ( kind === "slow" ) LogList.isTimes = true;
				return Manage.goTo( path );
			});
			return Build.row( { icon: "exclamation-circle" , name: Text.get( text , { name } ) , details: [ Build.sentence( reason ) ] , buttons: [ open , this.later( kind , name ) ] } );
		});
		rows.push( ...people.items.map( ( one ) => this.ofPeople( one ) ) );
		rows.unshift( ...asks.map( ( one ) => Asking.row( one ) ) );
		return [ Build.card( "" , Build.rows( rows , Text.get( "attention.nothing" ) ) , later > 0 && Build.line( Text.get( "attention.put_off" , { count: later } ) , "small text-body-secondary mt-3" ) ) ];
	},

	// ofPeople is a line that leads to the person, or to the People screen if they are gone.
	ofPeople( { kind , name , reason , account , instance } ) {
		const about = kind.startsWith( "place_" ) && reason ? PeopleList.day( reason ) : reason ?? "";
		const isThere = ![ "left_behind" , "invite_over" ].includes( kind );
		const open = Build.button( Text.get( "attention.open" ) , () => PeopleList.open( instance.id , isThere && account ) );
		return Build.row( { icon: "person-exclamation" , name: Text.get( this.OF_PEOPLE[ kind ] , { name , about } ) , details: [ instance.name ] , buttons: [ open ] } );
	},

	// ask gets what needs the person: `host` only for the owner, and `people` for everybody, because
	// it also says what concerns only them. `asks` has those who want to be let in, which can be for
	// anybody who can share a doc.
	async ask() {
		const [ people , { items: asks } ] = await Promise.all( [ Transport.send( "attention.mine" ) , Transport.send( "asking.list" ) ] );
		const host = people.is_owner ? await Transport.send( "attention.list" ) : null;
		this.isOwner = people.is_owner;
		Notices.show( people );
		this.count( asks.length + people.items.length + ( host?.items.length ?? 0 ) , Boolean( host ) || people.manages );
		return { host , people , asks };
	},

	// later puts one off. It is back sooner if it gets worse.
	later( kind , name ) {
		const until = ( text , time ) => Build.button( Text.get( text ) , async () => {
			await Transport.send( "attention.put_off" , { kind , name , for: time } );
			await Shell.open();
		});
		const press = Build.make( "button" , "btn btn-outline-secondary" , Text.get( "attention.later" ) );
		press.type = "button";
		const times = Build.make( "div" , "" , until( "attention.for_day" , "day" ) , until( "attention.for_week" , "week" ) );
		times.hidden = true;
		return Build.make( "host-menu" , "" , press , times );
	},

	// count shows the number, and the settings to whoever has some.
	count( count , manages ) {
		this.asked = performance.now();
		for ( const id of [ "bar-attention" , "bar-count" ] ) document.getElementById( id ).hidden = count === 0;
		document.getElementById( "bar-count" ).textContent = count;
		const text = Text.get( "attention.count" , { count } );
		document.getElementById( "bar-attention-text" ).textContent = text;
		document.getElementById( "bar-menu" ).setAttribute( "aria-label" , count === 0 ? Text.get( "nav.menu" ) : `${Text.get( "nav.menu" )}, ${text}` );
		// An admin who is not the owner has only the People screen.
		document.getElementById( "manage-nav" ).hidden = !this.isOwner;
		const settings = document.getElementById( "bar-manage" );
		settings.hidden = !manages;
		settings.pathname = this.isOwner ? "/_host/apps" : "/_host/people";
	},

	// look asks for the number. Whoever has nothing to manage gets none, and sees no settings.
	async look( isNow ) {
		if ( Shell.main || !isNow && performance.now() - this.asked < this.GOOD_FOR ) return;
		this.asked = performance.now();
		await this.ask().catch( ( error ) => console.error( error ) );
	},
};
