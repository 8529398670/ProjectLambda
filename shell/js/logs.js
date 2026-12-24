// The Logs screen: lines, and the times of each lambda.
const LogList = {
	HEADING: "logs.heading",

	isTimes: false,
	// What was looked for last. It stays while the shell is open.
	wanted: { since: "day" },
	sources: null,

	HOURS: { hour: 1 , day: 24 , week: 24 * 7 , all: 0 },

	async show() {
		const place = Build.make( "div" , "shell-manage" );
		const fill = async () => {
			const { isTimes } = this;
			const turn = Shell.turn;
			const shown = await ( isTimes ? this.times() : this.lines() );
			if ( isTimes === this.isTimes && turn === Shell.turn ) place.replaceChildren( ...shown );
		};
		await fill();
		return [ Build.tabs( Text.get( "logs.heading" ) , [ Text.get( "logs.lines_tab" ) , Text.get( "logs.times_tab" ) ] , Number( this.isTimes ) , ( at ) => {
			this.isTimes = at === 1;
			fill().catch( ( error ) => Screen.explain( error ) );
		} , place ) ];
	},

	async lines() {
		this.sources = await Transport.send( "logs.sources" );
		const list = Build.make( "div" , "shell-lines" );
		const older = Build.button( Text.get( "logs.older" ) , () => this.read( list , older ) );
		await this.read( list , older );
		return [ Build.card( "" , this.filter() ) , Build.card( "" , list , Build.buttons( older ) ) ];
	},

	filter() {
		const { wanted } = this;
		const any = [ "" , Text.get( "logs.any" ) ];
		const [ piece , instance , level , since ] = [
			Build.select( [ any , ...this.sources.pieces.map( ( { id , name } ) => [ id , name ] ) ] , wanted.piece ),
			Build.select( [ any , ...this.sources.instances.map( ( { id , name } ) => [ id , name ] ) ] , wanted.instance ),
			Build.select( [ any , ...[ "debug" , "info" , "warn" , "error" ].map( ( level ) => [ level , level ] ) ] , wanted.level ),
			Build.select( [ [ "hour" , Text.get( "logs.hour" ) ] , [ "day" , Text.get( "logs.day" ) ] , [ "week" , Text.get( "logs.week" ) ] , [ "all" , Text.get( "logs.all" ) ] ] , wanted.since ),
		];
		const [ text , request ] = [ Build.input( wanted.text ) , Build.input( wanted.request ) ];
		const form = Build.make( "form" , "shell-filter",
			Build.field( Text.get( "logs.piece" ) , piece ),
			Build.field( Text.get( "logs.instance" ) , instance ),
			Build.field( Text.get( "logs.level" ) , level ),
			Build.field( Text.get( "logs.since" ) , since ),
			Build.field( Text.get( "logs.text" ) , text ),
			Build.field( Text.get( "logs.request" ) , request ),
			Build.make( "button" , "btn btn-primary" , Text.get( "logs.search" ) ),
		);
		form.addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			this.wanted = { piece: piece.value , instance: instance.value , level: level.value , since: since.value , text: text.value.trim() , request: request.value.trim() };
			Shell.open();
		} );
		return form;
	},

	// read adds the lines before the last one that is shown.
	async read( list , older ) {
		const { since , ...wanted } = this.wanted;
		const input = Object.fromEntries( Object.entries( wanted ).filter( ( [ , value ] ) => value ) );
		if ( this.HOURS[ since ] ) input.since = new Date( Date.now() - this.HOURS[ since ] * 3_600_000 ).toISOString();
		const { items , next } = await Transport.send( "logs.read" , { ...input , cursor: older.dataset.next } );
		list.append( ...items.map( ( line ) => this.line( line ) ) );
		if ( !list.firstChild ) list.append( Build.empty( Text.get( "logs.none" ) ) );
		older.dataset.next = next;
		older.hidden = next === "";
	},

	line( { time , level , text , fields , name , instance , request } ) {
		const look = { warn: "text-bg-warning" , error: "text-bg-danger" }[ level ] ?? "text-bg-light";
		const when = new Date( time ).toLocaleString( [] , { dateStyle: "short" , timeStyle: "medium" } );
		const head = Build.make( "p" , "mb-0 small text-body-secondary" , Build.make( "span" , `badge ${look}` , level ) , ` ${when} · ${[ name , instance?.name ].filter( Boolean ).join( " · " )}` );
		const only = request !== this.wanted.request && Build.button( Text.get( "logs.same_request" ) , () => { this.wanted = { request , since: "all" }; return Shell.open(); } , "btn-link btn-sm p-0" );
		return Build.make( "div" , "shell-line" , head , ...this.said( text ) , fields && Build.more( Text.get( "logs.fields" ) , Build.code( JSON.stringify( fields , null , 2 ) ) ) , only );
	},

	// said is the text of an entry, cut to about 6 lines with a button to read all of it. The
	// button is only there when something is cut, which is known once the lines are laid out.
	said( text ) {
		const said = Build.make( "p" , "mb-0 shell-said is-clipped" , text );
		const button = Build.button( Text.get( "logs.more" ) , () => {
			const isCut = said.classList.toggle( "is-clipped" );
			button.textContent = Text.get( isCut ? "logs.more" : "logs.less" );
			button.setAttribute( "aria-expanded" , String( !isCut ) );
		} , "btn-link btn-sm p-0 shell-tap" );
		button.setAttribute( "aria-expanded" , "false" );
		button.hidden = true;
		new ResizeObserver( () => {
			if ( said.classList.contains( "is-clipped" ) ) button.hidden = said.scrollHeight <= said.clientHeight + 1;
		} ).observe( said );
		return [ said , button ];
	},

	// The times.

	ADVICE: {
		ready: "logs.advice_ready",
		warm: "logs.advice_warm",
		room: "logs.advice_room",
		nested: "logs.advice_nested",
		combine: "logs.advice_combine",
		code: "logs.advice_code",
	},

	async times() {
		const { items } = await Transport.send( "logs.times" );
		if ( items.length === 0 ) return [ Build.card( "" , Build.line( Text.get( "logs.no_times" ) , "" ) ) ];
		return items.map( ( one ) => {
			const as = ( ...names ) => Object.fromEntries( names.map( ( name ) => [ name , Build.milliseconds( one[ name ] ) ] ) );
			const advice = one.advice.map( ( { name , page } ) => Build.make( "div" , "alert alert-warning mt-3 mb-0",
				Build.line( Text.get( this.ADVICE[ name ] , { page: page ?? "" } ) , "" ),
				Build.buttons( Build.button( Text.get( "logs.dismiss_button" ) , async () => { await Transport.send( "logs.dismiss" , { id: one.id , advice: name } ); await Shell.open(); } ) ),
			) );
			return Build.card( one.name ?? "",
				Build.line( Text.get( "logs.usual" , as( "usual" , "slow" ) ) , "" ),
				Build.line( Text.get( "logs.parts" , as( "wait" , "start" , "own" , "nested" ) ) ),
				Build.line( Text.get( "logs.memory" , { used: Build.bytes( one.memory ) , most: Build.bytes( one.memory_limit ) , calls: one.calls } ) ),
				...advice,
			);
		} );
	},
};
