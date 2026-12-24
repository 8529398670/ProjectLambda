// The settings screens: what they have in common, and what needs the owner.
const Manage = {
	SCREENS: {
		"/_host/attention": () => Attention,
		"/_host/apps": () => AppList,
		"/_host/collections": () => CollectionList,
		"/_host/repos": () => RepoList,
		"/_host/logs": () => LogList,
		"/_host/jobs": () => JobList,
		"/_host/usage": () => Usage,
	},

	// What the next screen says first, such as that something was saved.
	said: "",

	has( path ) {
		return Object.hasOwn( this.SCREENS , path );
	},

	async open( path , isLate ) {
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
		Screen.show( "manage" );
		document.title = Text.get( screen.HEADING );
		this.tell( this.said );
		this.said = "";
	},

	tell( text ) {
		const said = document.getElementById( "manage-said" );
		said.textContent = text;
		said.hidden = text === "";
	},

	put( heading , shown ) {
		document.getElementById( "manage-heading" ).textContent = heading;
		document.getElementById( "manage-body" ).replaceChildren( ...shown.filter( Boolean ) );
	},

	// enter goes into one thing of a screen. Back leads out of it again. `work` gives the
	// heading and what to show.
	async enter( work ) {
		const turn = Shell.turn;
		const [ heading , ...shown ] = await work();
		if ( turn !== Shell.turn ) return;
		history.pushState( null , "" , location.pathname );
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
	leave( text ) {
		this.said = text;
		history.back();
	},

	// goTo opens another of the screens.
	goTo( path ) {
		history.pushState( null , "" , path );
		return Shell.open();
	},
};

// The list of what needs the owner, and the number on the bar.
const Attention = {
	HEADING: "attention.heading",

	// How long the number on the bar is good for while pages are opened, in milliseconds.
	GOOD_FOR: 60_000,
	asked: -Infinity,

	// What each kind says, and the screen for it.
	KINDS: {
		app: [ "attention.app" , "/_host/apps" ],
		config: [ "attention.config" , "/_host/usage" ],
		disk: [ "attention.disk" , "/_host/usage" ],
		release: [ "attention.release" , "/_host/repos" ],
		repo: [ "attention.repo" , "/_host/repos" ],
		secret: [ "attention.secret" , "/_host/repos" ],
		slow: [ "attention.slow" , "/_host/logs" ],
	},

	async show() {
		const { items } = await Transport.send( "attention.list" );
		this.count( items.length );
		const rows = items.filter( ( { kind } ) => Object.hasOwn( this.KINDS , kind ) ).map( ( { kind , name , reason } ) => {
			const [ text , path ] = this.KINDS[ kind ];
			return Build.row( { icon: "exclamation-circle" , name: Text.get( text , { name } ) , details: [ Build.sentence( reason ) ] , open: () => {
				if ( kind === "slow" ) LogList.isTimes = true;
				return Manage.goTo( path );
			} } );
		} );
		return [ Build.card( "" , Build.rows( rows , Text.get( "attention.nothing" ) ) ) ];
	},

	count( count ) {
		this.asked = performance.now();
		const [ bell , manage ] = [ document.getElementById( "bar-attention" ) , document.getElementById( "bar-manage" ) ];
		bell.hidden = count === 0;
		document.getElementById( "bar-count" ).textContent = count;
		bell.setAttribute( "aria-label" , Text.get( "attention.count" , { count } ) );
		manage.hidden = false;
		manage.setAttribute( "aria-label" , Text.get( "manage.settings" ) );
		document.getElementById( "manage-nav" ).hidden = false;
	},

	// look asks for the number. Only the owner gets one, and nobody else sees the settings.
	async look( isNow ) {
		if ( Shell.main || !isNow && performance.now() - this.asked < this.GOOD_FOR ) return;
		this.asked = performance.now();
		try {
			this.count( ( await Transport.send( "attention.list" ) ).items.length );
		} catch ( error ) {
			if ( error.code !== "not_allowed" ) return;
			for ( const id of [ "bar-attention" , "bar-manage" , "manage-nav" ] ) document.getElementById( id ).hidden = true;
		}
	},
};
