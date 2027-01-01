// The line that says that the host is away and how much waits for it, and the list of what waits.
// There the person leaves changes out, and says what is right where two people changed the same.
const WaitingPanel = {
	// How long the host can be away before the line says so, in milliseconds.
	QUIET: 1500,
	// How long something can wait while the host is there before the line says so, in milliseconds.
	SLOW: 10_000,
	// Since when something waits though the host is there, or 0.
	waitsSince: 0,
	timer: 0,
	// The longest value that is shown, in characters.
	MOST: 2000,

	start() {
		document.getElementById( "waiting-line" ).addEventListener( "click" , () => this.open() );
	},

	open() {
		this.problem( "" );
		this.draw();
		document.getElementById( "waiting" ).show();
		const page = Page.current;
		if ( !page ) return;
		const asks = Waiting.ofApp( page ).flatMap( ( { path , questions } ) => path === ( page.start || "/" ) ? questions : [] );
		Waiting.renew( page , asks ).then( () => this.draw() , ( error ) => console.warn( error ) );
	},

	// show brings the line and the open list up to date.
	show() {
		const page = Page.current;
		const line = document.getElementById( "waiting-line" );
		const all = Waiting.all();
		const asks = all.filter( ( { state } ) => state !== "waiting" ).length;
		clearTimeout( this.timer );
		if ( Waiting.isHeld || all.length === 0 ) this.waitsSince = 0; else this.waitsSince ||= Date.now();
		const left = Away.isAway ? Away.since + ( Away.isUpdating ? Updating.QUIET : this.QUIET ) - Date.now() : this.waitsSince > 0 ? this.waitsSince + this.SLOW - Date.now() : 0;
		if ( left > 0 ) this.timer = setTimeout( () => this.show() , left );
		const isAway = Away.isAway && left <= 0 && ( all.length > 0 || Boolean( page ) && !page.link );
		const text = asks > 0 ? Text.get( "waiting.asks" , { count: asks } ) : !isAway ? this.lateText( all , left ) : all.length > 0 ? Text.get( "waiting.count" , { count: all.length } ) : page.keptHere ? Text.get( "waiting.away_since" , { time: Build.time( new Date( page.keptHere.at ).toISOString() ) } ) : Text.get( "waiting.away" );
		if ( text !== "" && line.textContent !== text ) Screen.announce( text );
		line.textContent = text;
		line.hidden = text === "";
		if ( document.getElementById( "waiting" ).isOpen ) this.draw();
	},

	// lateText is for what waits though the host is there. A host that never takes it is not to
	// go unnoticed.
	lateText( all , left ) {
		if ( Maintenance.isOn && all.length > 0 ) return Text.get( "waiting.maintenance" , { count: all.length } );
		if ( this.waitsSince === 0 || left > 0 ) return "";
		const why = all.map( ( entry ) => Waiting.held.get( Waiting.placeOf( entry ) ) ).find( Boolean );
		return why ? Text.get( "waiting.late_why" , { count: all.length , reason: Screen.sayingOf( why ) } ) : Text.get( "waiting.late" , { count: all.length } );
	},

	problem( text ) {
		document.getElementById( "waiting-problem" ).textContent = text;
	},

	draw() {
		const all = Waiting.all();
		const list = document.getElementById( "waiting-list" );
		// Whoever has the focus in it would lose it.
		const what = JSON.stringify( [ Waiting.isHeld , all.map( ( { once , state , questions } ) => [ once , state , questions.map( ( { theirs } ) => theirs ?? null ) ] ) ] );
		if ( list.dataset.shown === what && list.childElementCount > 0 ) return;
		list.dataset.shown = what;
		// Safari deletes what a site keeps after a week without use, but not for the home screen.
		const home = all.length > 0 && navigator.standalone === false ? [ Build.line( Text.get( "waiting.home_screen" ) , "mb-3" ) ] : [];
		list.replaceChildren( Build.line( Text.get( Away.isAway ? "waiting.help_away" : Maintenance.isOn ? "waiting.help_maintenance" : "waiting.help" ) , "mb-3" ) , ...home , Build.rows( all.map( ( entry ) => this.one( entry ) ) , Text.get( "waiting.empty" ) ) );
	},

	button( text , work , look ) {
		const button = Build.make( "button" , `btn ${look ?? "btn-outline-secondary"}` , text );
		button.type = "button";
		button.addEventListener( "click" , async () => {
			if ( button.disabled ) return;
			button.disabled = true;
			this.problem( "" );
			try { await work(); } catch ( error ) { this.problem( Screen.sayingOf( error ) ); } finally {
				button.disabled = false;
				this.show();
			}
		});
		return button;
	},

	// nameOf says what a change is about.
	nameOf( { act: { label } , kind , name , changes } ) {
		if ( label ) return label;
		if ( kind === "start" ) return name;
		const names = [ ...new Set( changes.map( ( one ) => one.name || Text.get( "undo.something" ) ) ) ];
		return names.length > 1 ? Text.get( "undo.and_more" , { name: names[ 0 ] , count: names.length - 1 } ) : names[ 0 ];
	},

	one( entry ) {
		const { once , at , state , questions , why , said } = entry;
		const drop = this.button( Text.get( "waiting.drop" ) , async () => {
			if ( await Ask.show( Text.get( "waiting.drop_heading" ) , Text.get( "waiting.drop_text" , { name: this.nameOf( entry ) } ) , Text.get( "waiting.drop" ) , Text.get( "ask.not_now" ) ) ) await Waiting.drop( once );
		});
		const reason = state === "refused" ? Text.get( "waiting.refused" , { reason: why === "changed" ? Text.get( "waiting.keeps_changing" ) : Text.get( `errors.${why}` ) || said } ) : state === "old" && Text.get( "waiting.old" );
		const again = this.button( Text.get( state === "old" ? "waiting.save_again" : "waiting.again" ) , () => Waiting.again( once ) );
		const isSent = state === "waiting" && entry.wasSent;
		const copy = entry.kind === "docs" && this.button( Text.get( "waiting.copy" ) , () => Screen.copy( copy , this.textOf( entry ) , drop ) );
		// One doc has one answer, however many changes of it there are.
		const seen = new Set();
		const asked = questions.filter( ( { kind , of , id } ) => kind !== "gone" || !seen.has( `${of}/${id}` ) && seen.add( `${of}/${id}` ) );
		// What belongs to the page that is open needs no name.
		const page = Page.current;
		const from = Waiting.isOf( entry , page ) ? [] : [ entry.app.name , entry.account !== page?.me.id && entry.who ].filter( Boolean );
		if ( state === "asks" ) return Build.make( "div" , "shell-waiting-one" , from.length > 0 && Build.line( from.join( " · " ) , "small mb-2" ) , ...asked.map( ( question ) => this.question( entry , question ) ) , Build.buttons( copy ) );
		return Build.row( { icon: entry.kind === "start" ? "play" : "pencil" , name: this.nameOf( entry ) , details: [ ...from , Build.time( at ) ] , problem: reason , buttons: [ state !== "waiting" && copy , state !== "waiting" && again , !isSent && drop ] } );
	},

	// textOf is what somebody wrote, to take it elsewhere.
	textOf( { changes } ) {
		return changes.map( ( { input } ) => this.valueOf( { value: input.data ?? input.fields ?? input.items ?? input.by ?? null } ) ).join( "\n\n" );
	},

	valueOf( found ) {
		if ( !found || found.value === null ) return "";
		return typeof found.value === "string" ? found.value : JSON.stringify( found.value , null , "\t" );
	},

	// fieldOf gives what the app calls a field, which is in its language.yaml as fields.<path>.
	fieldOf( path , entry ) {
		const names = Fields.path( path , "path" );
		return Waiting.isOf( entry , Page.current ) && Page.current.text?.[ `fields.${names.join( "." )}` ] || names.join( " › " );
	},

	// question shows two values side by side, or what else there is to choose.
	question( entry , question ) {
		const { kind , name , path , mine , theirs } = question;
		const about = name || Text.get( "undo.something" );
		const choose = ( text , isMine , look ) => this.button( text , () => Waiting.choose( entry.once , question , isMine ) , look );
		const side = ( heading , found , button ) => {
			const text = this.valueOf( found );
			const value = Build.make( "p" , "shell-waiting-value" , text === "" ? Text.get( "waiting.nothing" ) : text.length > this.MOST ? `${text.slice( 0 , this.MOST )}…` : text );
			value.tabIndex = 0;
			return Build.make( "div" , "shell-waiting-side" , Build.make( "strong" , "small" , heading ) , value , button );
		};
		if ( kind === "field" || kind === "told" ) {
			const heading = Build.make( "h3" , "h6" , Text.get( kind === "told" ? "waiting.not_used" : "waiting.both_changed" , { name: about , field: this.fieldOf( path , entry ) } ) );
			return Build.make( "div" , "shell-waiting-question" , heading , Build.make( "div" , "shell-waiting-sides" , side( Text.get( "waiting.mine" ) , mine , choose( Text.get( "waiting.use_mine" ) , true ) ) , side( Text.get( "waiting.theirs" ) , theirs , choose( Text.get( kind === "told" ? "waiting.fine" : "waiting.use_theirs" ) , false ) ) ) );
		}
		// It is about a whole doc.
		const [ text , yes , no ] = { gone: [ "waiting.gone" , "waiting.bring_back" , "waiting.drop" ] , delete: [ "waiting.delete" , "waiting.delete_yes" , "waiting.keep" ] , taken: [ "waiting.taken" , "waiting.make_other" , "waiting.drop" ] }[ kind ];
		return Build.make( "div" , "shell-waiting-question" , Build.make( "h3" , "h6" , Text.get( text , { name: about } ) ) , Build.buttons( choose( Text.get( yes ) , true ) , choose( Text.get( no ) , false ) ) );
	},
};
