// The Repos and releases screen.
const RepoList = {
	HEADING: "repos.heading",

	// How long the screen waits for a look at the repos, and how often it asks, in
	// milliseconds.
	LOOK_FOR: 120_000,
	LOOK_EVERY: 1000,
	// How many releases of a repo are shown.
	RELEASES: 10,

	async show() {
		const [ { items , is_replaced } , { repos , pieces } ] = await Promise.all( [ Transport.send( "repos.all" ) , Transport.send( "releases.list" ) ] );
		const cards = items.map( ( repo ) => this.card( repo , repos.find( ( { name } ) => name === repo.name )?.releases ?? [] , pieces ) );
		const look = Build.button( Text.get( "repos.look_button" ) , () => this.look() );
		const add = Build.button( Text.get( "repos.add_button" ) , () => Manage.enter( () => this.add() ) , "btn-primary" );
		return [ is_replaced && Build.make( "p" , "alert alert-warning" , Text.get( "attention.config" ) ) , ...cards , items.length === 0 && Build.card( "" , Build.line( Text.get( "repos.empty" ) , "" ) ) , Build.buttons( look , add ) ];
	},

	card( repo , releases , pieces ) {
		const own = pieces.filter( ( piece ) => piece.repo === repo.name ).sort( ( one , other ) => Fields.compareTexts( one.name , other.name ) );
		// A page or lambda that never went live is only in the releases.
		const rows = own.map( ( piece ) => this.piece( piece , releases[ 0 ]?.parts.find( ( { id } ) => id === piece.id ) ) );
		const settings = Build.button( Text.get( "repos.settings" ) , () => Manage.enter( () => this.settings( repo ) ) );
		return Build.card( repo.name,
			Build.line( repo.address ?? repo.folder ),
			repo.problem && Build.make( "p" , "alert alert-danger mt-2" , Build.sentence( repo.problem ) ),
			Build.rows( rows , Text.get( "repos.no_pieces" ) ),
			releases.length > 0 && Build.more( Text.get( "repos.releases" ) , ...releases.slice( 0 , this.RELEASES ).map( ( release ) => this.release( release ) ) ),
			repo.address && Build.buttons( settings ),
		);
	},

	short( commit ) {
		return commit.slice( 0 , 10 );
	},

	state( state ) {
		return Text.get( {
			found: "repos.state_found",
			building: "repos.state_building",
			checking: "repos.state_checking",
			live: "repos.state_live",
			failed: "repos.state_failed",
			waiting: "repos.state_waiting",
			held: "repos.state_held",
			gone: "repos.state_gone",
		}[ state ] );
	},

	piece( piece , part ) {
		const live = piece.versions.find( ( { id } ) => id === piece.live );
		const details = [ live ? Text.get( "repos.live" , { commit: this.short( live.commit ) } ) : Text.get( "repos.not_live" ) , piece.stays && Text.get( "repos.stays" ) ];
		const isBad = part && part.state !== "live";
		if ( isBad && part.state !== "failed" ) details.push( `${this.state( part.state )} ${Build.sentence( part.reason ) ?? ""}` );
		const problem = isBad && part.state === "failed" ? `${this.state( part.state )} ${Build.sentence( part.reason ) ?? ""}` : "";
		return Build.row( { icon: piece.kind === "page" ? "window" : "lightning" , name: piece.name , details , problem , open: () => Manage.enter( () => this.versions( piece ) ) } );
	},

	// release shows its parts by set. What is in one set went live together, or not at all.
	release( { commit , began , ended , parts } ) {
		const sets = Map.groupBy( parts , ( { set , name } ) => set ?? name );
		const shown = [ ...sets.values() ].map( ( set ) => Build.make( "div" , "shell-set" , ...set.map( ( { name , state , reason } ) =>
			Build.line( `${name}: ${this.state( state )} ${Build.sentence( reason ) ?? ""}` , state === "failed" ? "small text-danger" : "small" ) ) ) );
		const time = ended ? Build.time( ended ) : Text.get( "repos.going" , { time: Build.time( began ) } );
		return Build.more( `${this.short( commit )} · ${time}` , ...shown );
	},

	async look() {
		const turn = Shell.turn;
		const { look } = await Transport.send( "repos.look" );
		const end = Date.now() + this.LOOK_FOR;
		let isDone = false;
		while ( !isDone && Date.now() < end ) {
			await new Promise( ( resolve ) => { setTimeout( resolve , this.LOOK_EVERY ); } );
			if ( turn !== Shell.turn ) return;
			isDone = ( await Transport.send( "repos.is_done" , { look } ) ).is_done;
		}
		Manage.said = Text.get( isDone ? "repos.looked" : "repos.still_going" );
		await Shell.open();
	},

	// The settings of a repo.

	// send saves something, and goes back to the list if the host takes it.
	async send( verb , input , text ) {
		const { problem } = await Transport.send( verb , input );
		if ( problem ) throw new HostError( 400 , { code: "" , message: Build.sentence( problem ) } );
		Manage.leave( text );
	},

	add() {
		const [ name , address , token ] = [ Build.input() , Build.input() , Build.input( "" , "password" ) ];
		address.placeholder = "https://github.com/you/apps";
		const save = Build.button( Text.get( "repos.add_button" ) , () => this.send( "repos.add" , { name: name.value.trim() , address: address.value.trim() , token: token.value.trim() } , Text.get( "repos.added" ) ) , "btn-primary" );
		return [ Text.get( "repos.add_button" ) , Build.card( "",
			Build.field( Text.get( "repos.name" ) , name , Text.get( "repos.name_help" ) ),
			Build.field( Text.get( "repos.address" ) , address ),
			Build.field( Text.get( "repos.token" ) , token , Text.get( "repos.token_help" ) ),
			Build.buttons( save ),
		) ];
	},

	settings( repo ) {
		const address = Build.input( repo.address );
		const every = Build.input( String( repo.check_every / 60 ) , "number" );
		Object.assign( every , { min: "0" , step: "any" } );
		const token = this.secret( repo , "token" , repo.has_token );
		const hook = this.secret( repo , "webhook_secret" , repo.has_webhook_secret );
		const save = Build.button( Text.get( "editor.save" ) , () => {
			const input = { name: repo.name , ...token.changed() , ...hook.changed() };
			// What nobody touched stays as it is in the file.
			if ( address.value.trim() !== repo.address ) input.address = address.value.trim();
			const seconds = Math.round( Number( every.value ) * 60 );
			if ( seconds !== repo.check_every ) input.check_every = seconds;
			return this.send( "repos.change" , input , Text.get( "editor.saved" ) );
		} , "btn-primary" );
		const remove = Devices.button( "devices.remove" , () => this.send( "repos.remove" , { name: repo.name } , Text.get( "repos.removed" ) ) );
		return [
			repo.name,
			Build.card( "",
				Build.field( Text.get( "repos.address" ) , address ),
				Build.field( Text.get( "repos.token" ) , token.input , Text.get( "repos.token_help" ) ),
				token.buttons,
				Build.field( Text.get( "repos.every" ) , every ),
				Build.field( Text.get( "repos.secret" ) , hook.input , Text.get( "repos.secret_help" , { address: repo.hook } ) ),
				hook.buttons,
				Build.buttons( save ),
			),
			Build.card( Text.get( "repos.remove_heading" ) , Build.line( Text.get( "repos.remove_help" ) , "" ) , Build.buttons( remove ) ),
		];
	},

	// secret is a field with dots. The host gives the value only after Show.
	secret( repo , name , isThere ) {
		const input = Build.input( "" , "password" );
		input.placeholder = isThere ? "••••••••••••" : "";
		let known = "";
		const show = Build.button( Text.get( "repos.show" ) , async () => {
			const { value } = await Transport.send( "repos.show" , { name: repo.name , secret: name } );
			known = value ?? "";
			Object.assign( input , { value: known , type: "text" } );
			show.hidden = true;
		} );
		const remove = Devices.button( "devices.remove" , () => this.send( "repos.change" , { name: repo.name , [ name ]: "" } , Text.get( "editor.saved" ) ) );
		return {
			input,
			buttons: isThere && Build.make( "div" , "shell-buttons" , show , remove ),
			changed: () => input.value.trim() && input.value.trim() !== known ? { [ name ]: input.value.trim() } : {},
		};
	},

	// The versions of a page or lambda.

	versions( piece ) {
		const rows = piece.versions.map( ( version ) => {
			const isLive = version.id === piece.live;
			const details = [ Build.time( version.found ) , isLive && Text.get( "repos.state_live" ) , version.size > 0 && Build.bytes( version.size ) ];
			const buttons = [
				piece.has_image && Build.button( Text.get( "repos.log" ) , () => this.log( piece , version ) , "btn-outline-secondary btn-sm" ),
				!isLive && version.built && !version.failed && Build.button( Text.get( "repos.go_back" ) , () => this.order( "releases.go_back" , { id: piece.id , commit: version.commit } ) , "btn-outline-secondary btn-sm" ),
			];
			const problem = version.failed && Build.sentence( version.failed );
			return Build.make( "div" , "" , Build.row( { name: this.short( version.commit ) , details , problem , buttons } ) );
		} );
		const orders = [
			piece.stays && Build.button( Text.get( "repos.follow" ) , () => this.order( "releases.follow" , { id: piece.id } ) , "btn-primary" ),
			piece.previous && !piece.stays && Build.button( Text.get( "repos.previous" ) , () => this.order( "releases.go_back" , { id: piece.id } ) ),
			piece.has_image && Build.button( Text.get( "repos.build" ) , () => this.order( "releases.build" , { id: piece.id , is_fresh: true } ) ),
		];
		const about = Text.get( piece.stays ? "repos.stays_help" : "repos.go_back_help" );
		return [ piece.name , Build.card( "" , Build.line( about , "" ) , orders.some( Boolean ) && Build.buttons( ...orders ) ) , Build.card( Text.get( "repos.versions" ) , Build.rows( rows , Text.get( "repos.not_live" ) ) ) ];
	},

	async order( verb , input ) {
		const { is_working , problem , others } = await Transport.send( verb , input );
		if ( problem ) throw new HostError( 400 , { code: "" , message: Build.sentence( problem ) } );
		const together = others?.length > 0 ? " " + Text.get( "repos.others" , { names: others.join( ", " ) } ) : "";
		Manage.leave( Text.get( is_working ? "repos.still_going" : "repos.done" ) + together );
	},

	log( piece , version ) {
		return Manage.enter( async () => {
			const { lines , is_cut } = await Transport.send( "releases.log" , { id: piece.id , version: version.id } );
			const text = lines.map( ( line ) => line.text ).join( "\n" ) || Text.get( "logs.none" );
			return [ `${piece.name} · ${this.short( version.commit )}` , Build.card( "" , is_cut && Build.line( Text.get( "repos.log_cut" ) ) , Build.code( text ) ) ];
		} );
	},
};
