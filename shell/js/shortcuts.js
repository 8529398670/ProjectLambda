// The keys that do something: those of the host, which work everywhere, and those of the page
// that is open. Each person can choose others, or none.
const Shortcuts = {
	// How many one page can have, and how many keys each of them.
	MOST: 200,
	MOST_KEYS: 4,

	// The host's own, with their usual keys.
	OF_HOST: [
		{ id: "list" , usual: [ "?" ] , run: () => Shortcuts.showList() },
		{ id: "undo" , usual: [ "Mod+z" ] , run: () => Undo.press( "undo" ) },
		{ id: "redo" , usual: Strokes.isMac ? [ "Mod+Shift+z" ] : [ "Mod+Shift+z" , "Mod+y" ] , run: () => Undo.press( "redo" ) },
		{ id: "history" , usual: [ "h" ] , run: () => Past.open() },
		{ id: "bar" , usual: [ "Mod+/" ] , run: () => Bar.move() },
	],

	// What the person chose, by ID: keys, or an empty text for none.
	chosen: {},
	// The page that is open: its app, what the person chose there, and those it added.
	page: null,

	start() {
		addEventListener( "keydown" , ( event ) => this.press( event ) );
		document.getElementById( "bar-shortcuts" ).addEventListener( "click" , () => this.showList() );
	},

	// take uses what the account says. Before setup there is nothing.
	take( look ) {
		if ( !look ) return;
		this.chosen = look.of_host;
		if ( this.page && look.app === this.page.app ) this.page.chosen = look.of_app;
	},

	open( { app , text , look } ) {
		this.page = { app: look.app , name: app.name , text , chosen: {} , added: new Map() };
		this.take( look );
	},

	// again is for a page that loaded again. It adds everything once more.
	again() {
		this.page?.added.clear();
	},

	close() {
		this.page = null;
	},

	// ofHost gives those that do something here. Whoever has only a link has nothing to undo.
	ofHost() {
		return this.OF_HOST.filter( ( { id } ) => !Visits.here || [ "list" , "bar" ].includes( id ) );
	},

	// all gives every shortcut with the keys that it has now. What a person chose comes first,
	// for the page before the host. After that come the usual keys, and one that finds its own
	// taken has none and names the other in `taken`.
	all() {
		const chosen = ( from , id ) => Object.hasOwn( from , id ) ? from[ id ] : undefined;
		const kinds = [
			...[ ...this.page?.added.values() ?? [] ].map( ( { id , usual } ) => ( { id , usual , of: "page" , name: this.page.text[ `shortcuts.${id}` ] || id , own: chosen( this.page.chosen , id ) } ) ),
			...this.ofHost().map( ( { id , usual } ) => ( { id , usual , of: "host" , name: Text.get( `shortcuts.${id}` ) , own: chosen( this.chosen , id ) } ) ),
		];
		const used = new Map();
		const give = ( shortcut , wanted ) => {
			shortcut.keys = wanted.filter( ( keys ) => !used.has( keys ) );
			if ( shortcut.keys.length < wanted.length ) shortcut.taken = used.get( wanted.find( ( keys ) => used.has( keys ) ) ).name;
			for ( const keys of shortcut.keys ) used.set( keys , shortcut );
		};
		for ( const shortcut of kinds ) if ( shortcut.own !== undefined ) give( shortcut , [ Strokes.clean( shortcut.own ) ].filter( Boolean ) );
		for ( const shortcut of [ ...kinds ].reverse() ) if ( shortcut.own === undefined ) give( shortcut , shortcut.usual );
		return kinds;
	},

	// forPage gives what the library in the page has to know.
	forPage() {
		const all = this.all();
		const only = ( of ) => all.filter( ( shortcut ) => shortcut.of === of ).map( ( { id , keys } ) => ( { id , keys } ) );
		return { host: only( "host" ) , page: only( "page" ) };
	},

	// answer does what a page asks: to add one, to remove one, or to show the list.
	answer( { add , remove , show } ) {
		if ( show === true ) this.showList();
		if ( typeof remove === "string" ) this.page.added.delete( remove );
		if ( !add ) return {};
		const shortcut = this.read( add );
		this.page.added.set( shortcut.id , shortcut );
		// Another one of the page can have fewer keys now.
		Frame.tell( { event: "shortcuts" , ...this.forPage() } );
		return { keys: this.all().find( ( { id , of } ) => of === "page" && id === shortcut.id ).keys };
	},

	read( { id , keys } ) {
		if ( typeof id !== "string" || !/^[A-Za-z0-9_-]{1,60}$/.test( id ) ) throw Fields.wrong( "id" , "The ID of a shortcut has 1 to 60 letters, digits, - and _." );
		if ( !Array.isArray( keys ) || keys.length < 1 || keys.length > this.MOST_KEYS ) throw Fields.wrong( "keys" , `A shortcut has 1 to ${this.MOST_KEYS} keys.` );
		const usual = keys.map( ( one ) => typeof one === "string" ? Strokes.clean( one ) : "" );
		const wrong = usual.indexOf( "" );
		if ( wrong !== -1 ) throw Fields.wrong( "keys" , `${JSON.stringify( keys[ wrong ] )} cannot be a shortcut. Write it as n, ? or Mod+Shift+k.` );
		if ( !this.page.added.has( id ) && this.page.added.size >= this.MOST ) throw Fields.wrong( "id" , `A page can have ${this.MOST} shortcuts at most.` );
		const others = [
			...this.OF_HOST.map( ( { id , usual } ) => ( { name: Text.get( `shortcuts.${id}` ) , usual } ) ),
			...[ ...this.page.added.values() ].filter( ( other ) => other.id !== id ).map( ( other ) => ( { name: other.id , usual: other.usual } ) ),
		];
		for ( const other of others ) {
			const both = usual.find( ( one ) => other.usual.includes( one ) );
			if ( both ) throw Docs.failure( 409 , "shortcut_taken" , `The keys ${both} belong to “${other.name}”.` , { keys: both , name: other.name } );
		}
		return { id , usual: [ ...new Set( usual ) ] };
	},

	// press is for keys while the shell has the focus. What is pressed in a page is not heard
	// here, and the library there does the same.
	press( event ) {
		if ( event.defaultPrevented || document.querySelector( "dialog[open]" ) ) return;
		const keys = Strokes.pressed( event );
		if ( !keys || !Strokes.counts( keys , event.target ) ) return;
		const found = this.all().find( ( shortcut ) => shortcut.keys.includes( keys ) );
		if ( !found ) return;
		event.preventDefault();
		if ( found.of === "host" ) return this.run( found.id );
		// What it opens there may want the keys.
		Frame.focus( () => Frame.tell( { event: "shortcut" , id: found.id } ) );
	},

	// run does one of the host's own, also for a page that says it was pressed there.
	run( id ) {
		if ( document.querySelector( "dialog[open]" ) ) return;
		// A menu that is open, or a page that is not there any more, changes nothing here.
		this.ofHost().find( ( shortcut ) => shortcut.id === id )?.run();
	},

	// The list.

	showList() {
		const dialog = document.getElementById( "shortcuts" );
		if ( dialog.isOpen || document.querySelector( "dialog[open]" ) ) return;
		this.draw();
		dialog.show();
	},

	draw( focused = "" ) {
		const all = this.all();
		const part = ( of , heading ) => {
			const rows = all.filter( ( shortcut ) => shortcut.of === of ).map( ( shortcut ) => this.row( shortcut ) );
			return rows.length > 0 ? [ Build.make( "h3" , "h6 mt-3 mb-0" , heading ) , Build.make( "div" , "shell-rows" , ...rows ) ] : [];
		};
		const list = document.getElementById( "shortcuts-list" );
		list.replaceChildren( ...part( "page" , this.page?.name ) , ...part( "host" , Text.get( "shortcuts.everywhere" ) ) );
		if ( focused ) list.querySelector( `[data-shortcut="${focused}"] button` )?.focus();
	},

	row( shortcut ) {
		const { name , keys , taken , own , of , id } = shortcut;
		const shown = Build.make( "span" , "shell-keys" , ...keys.length > 0 ? keys.map( ( one ) => this.caps( one ) ) : [ Build.make( "span" , "text-body-secondary" , Text.get( "shortcuts.none" ) ) ] );
		const small = "btn-outline-secondary btn-sm";
		const change = Build.button( Text.get( "shortcuts.change" ) , () => this.listen( shortcut , row , shown , change ) , small );
		// Several buttons have the same text, so each one also has what it is for.
		const buttons = [ change , own !== "" && Build.button( Text.get( "shortcuts.off" ) , () => this.save( shortcut , "" ) , small ) , own !== undefined && Build.button( Text.get( "shortcuts.usual" ) , () => this.save( shortcut ) , small ) ].filter( Boolean );
		for ( const button of buttons ) button.setAttribute( "aria-label" , `${button.textContent}: ${name}` );
		const row = Build.make( "div" , "shell-row" , Build.make( "div" , "shell-row-words" , Build.make( "strong" , "" , name ) , shown , taken && Build.make( "span" , "small text-body-secondary" , Text.get( "shortcuts.taken" , { name: taken } ) ) ) , Build.make( "div" , "shell-row-buttons" , ...buttons ) );
		row.dataset.shortcut = `${of}-${id}`;
		return row;
	},

	caps( keys ) {
		const caps = Build.make( "kbd" , "shell-cap" );
		caps.textContent = Strokes.caps( keys ).join( Strokes.isMac ? "" : "+" );
		return caps;
	},

	// listen waits for the new keys of a shortcut. Escape or going elsewhere leaves it as it was.
	listen( shortcut , row , shown , button ) {
		const problem = document.getElementById( "shortcuts-problem" );
		problem.textContent = "";
		shown.replaceChildren( Build.make( "span" , "" , Text.get( "shortcuts.press" ) ) );
		return new Promise( ( resolve , reject ) => {
			const field = Build.make( "span" , "shell-listens" );
			// A button that is being worked on has no focus, and the keys have to arrive somewhere.
			field.tabIndex = 0;
			field.setAttribute( "role" , "textbox" );
			field.setAttribute( "aria-label" , `${Text.get( "shortcuts.press" )} ${shortcut.name}` );
			shown.append( field );
			const leave = () => {
				field.removeEventListener( "blur" , leave );
				this.draw( `${shortcut.of}-${shortcut.id}` );
				resolve();
			};
			field.addEventListener( "blur" , leave );
			field.addEventListener( "keydown" , ( event ) => {
				if ( event.key === "Tab" ) return;
				event.preventDefault();
				event.stopPropagation();
				if ( event.key === "Escape" ) return leave();
				const keys = Strokes.clean( Strokes.pressed( event ) );
				if ( !keys ) return;
				const other = this.all().find( ( one ) => one.keys.includes( keys ) && ( one.id !== shortcut.id || one.of !== shortcut.of ) );
				if ( other ) {
					problem.textContent = Text.get( "shortcuts.used" , { keys: Strokes.caps( keys ).join( " " ) , name: other.name } );
					return;
				}
				field.removeEventListener( "blur" , leave );
				this.save( shortcut , keys ).then( resolve , reject );
			});
			field.focus();
		});
	},

	// save keeps other keys, none with an empty text, or without `keys` the usual ones again.
	async save( { id , of } , keys ) {
		const problem = document.getElementById( "shortcuts-problem" );
		problem.textContent = "";
		try {
			this.take( await Transport.send( "shortcuts.save" , { id , keys , ...of === "page" && { app: this.page.app } } ) );
		} catch ( error ) {
			// The list is over everything else, so it says it itself.
			problem.textContent = Screen.sayingOf( error );
		}
		this.draw( `${of}-${id}` );
		Frame.tell( { event: "shortcuts" , ...this.forPage() } );
	},
};

// The bar over everything: Home, back and forward, the name of the app, and the menu.
const Bar = {
	// Whether the page draws its own.
	isAway: false,

	start() {
		document.getElementById( "bar-back" ).addEventListener( "click" , () => history.back() );
		document.getElementById( "bar-forward" ).addEventListener( "click" , () => history.forward() );
		// Whoever went into it with the keys and leaves it again needs it no more.
		this.element.addEventListener( "focusout" , ( { relatedTarget } ) => {
			if ( this.isHidden && !this.element.contains( relatedTarget ) && !this.element.querySelector( "host-menu" ).isOpen ) this.element.hidden = true;
		});
	},

	get element() {
		return document.getElementById( "bar" );
	},

	// The instance is named if the person is there only because it is linked with theirs.
	show( app , instance = "" ) {
		document.getElementById( "bar-app" ).textContent = instance ? Text.get( "linked.bar" , { app , instance } ) : app;
		this.element.hidden = this.isHidden;
	},

	// While a page follows where the person is, the bar says so and stays.
	get isHidden() {
		return this.isAway && !Place.page;
	},

	hide( isAway ) {
		this.isAway = isAway;
		this.element.hidden = this.isHidden;
	},

	// move takes the keys from the bar to what is below it, or back into the bar.
	move() {
		if ( !this.element.contains( document.activeElement ) ) {
			this.element.hidden = false;
			return document.getElementById( Visits.here ? "bar-back" : "bar-home" ).focus();
		}
		if ( Frame.element ) Frame.focus(); else document.getElementById( "main" ).focus();
	},
};
