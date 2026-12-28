// The public sites: what waits for the owner's yes, what is live, and going back to a version from
// before. Also the question that comes before something of an end-to-end doc is published.
const Sites = {
	HEADING: "sites.heading",
	PATH: "/_host/sites",
	// What was asked in this browser: accounts, each with the addresses that they said yes to.
	KEPT: "sites-asked",

	async show() {
		const { items } = await Transport.send( "sites.settings" );
		if ( items.length === 0 && !Shell.isOwner ) throw new HostError( 403 , { code: "not_allowed" , message: Text.get( "nothing.body" ) , source: "browser" } );
		return [
			Build.card( "" , Build.line( Text.get( "sites.body" ) , "" ) , Build.rows( items.map( ( one ) => this.row( one ) ) , Text.get( "sites.none" ) ) ),
			Shell.isOwner && Build.card( Text.get( "sites.new" ) , Build.line( Text.get( "sites.how" ) , "mb-0" ) ),
		];
	},

	row( one ) {
		const { allowed , wanted , live , times = [] } = one;
		const name = `${one.name} (${one.app_name})`;
		return Build.row( {
			icon: "globe2",
			name,
			details: [
				( allowed ?? wanted ).address,
				live ? Text.get( "sites.live" , { time: Build.time( live.made ) , count: live.files } ) : allowed && Text.get( "sites.empty" ),
				...times.map( ( time ) => Text.get( "sites.waits" , { time: Build.time( time ) } ) ),
				one.used > 0 && Text.get( "sites.used" , { bytes: Build.bytes( one.used ) } ),
			],
			problem: wanted ? Text.get( allowed ? "sites.changed" : "sites.wanted" ) : one.problem && Text.get( "sites.problem" , { reason: Build.sentence( one.problem ) } ),
			buttons: [
				wanted && Build.button( Text.get( "sites.look" ) , () => Manage.enter( () => [ name , this.question( one ) ] ) , "btn-primary btn-sm" ),
				allowed && one.is_owner && this.test( one ),
				live && Build.button( Text.get( "sites.versions" ) , () => Manage.enter( () => this.versions( one , name ) ) , "btn-outline-secondary btn-sm" ),
			],
		});
	},

	// question shows all of what the owner says yes to.
	question( { app , name , wanted , sum } ) {
		const { address , instance , published_by: lambdas , allowed_hosts: hosts , framed_by: frames } = wanted;
		const yes = Build.button( Text.get( "ask.allow" ) , async () => {
			await Transport.send( "sites.allow" , { app , name , sum } );
			Manage.said = Text.get( "sites.allowed" , { address } );
			history.back();
		} , "btn-primary" );
		return Build.card( "",
			Build.line( Text.get( "sites.allow" , { address } ) , "mb-3" ),
			Build.line( Text.get( "sites.instance" , { instance: instance ?? "" } ) , "mb-1" ),
			Build.line( Text.get( "sites.lambdas" , { lambdas: lambdas.join( ", " ) } ) , "mb-1 text-break" ),
			hosts.length > 0 && Build.line( Text.get( "sites.hosts" , { hosts: hosts.join( ", " ) } ) , "mb-1 text-break" ),
			frames.length > 0 && Build.line( Text.get( "sites.frames" , { frames: frames.join( ", " ) } ) , "mb-1 text-break" ),
			Build.line( Text.get( "sites.route" ) , "small text-body-secondary mt-3" ),
			Build.buttons( yes , Build.button( Text.get( "ask.no" ) , () => history.back() ) ),
		);
	},

	// test looks whether the address leads to the site server.
	test( { app , name , allowed: { address } } ) {
		const button = Build.button( Text.get( "sites.test" ) , async () => {
			Manage.tell( Text.get( "sites.testing" ) );
			const { found } = await Transport.send( "sites.test" , { app , name } );
			const said = { yes: () => Text.get( "sites.found" , { address } ) , other: () => Text.get( "sites.found_other" , { address } ) , nobody: () => Text.get( "sites.found_nobody" , { address } ) };
			Manage.tell( said[ found ]() );
		} , "btn-outline-secondary btn-sm" );
		return button;
	},

	async versions( { app , name } , heading ) {
		const { items } = await Transport.send( "sites.versions" , { app , name } );
		const rows = items.map( ( one ) => Build.row( {
			icon: "clock-history",
			name: Build.time( one.made ),
			details: [
				one.is_live && Text.get( "sites.is_live" ),
				one.same_as && Text.get( "sites.went_back" ),
				one.lambda && Text.get( "sites.made_by" , { lambda: one.lambda , count: one.changed } ),
				one.returns > 0 && Text.get( "sites.returns" , { count: one.returns } ),
			],
			buttons: [ !one.is_live && Build.button( Text.get( "sites.go_back" ) , () => this.goBack( { app , name } , one ) , "btn-outline-secondary btn-sm" ) ],
		}));
		return [ heading , Build.card( "" , Build.line( Text.get( "sites.versions_body" ) , "" ) , Build.rows( rows , Text.get( "sites.empty" ) ) ) ];
	},

	async goBack( site , { version , made , returns , paths = [] } ) {
		const text = [ Text.get( "sites.go_back_text" , { time: Build.time( made ) } ) ];
		if ( returns > 0 ) text.push( Text.get( "sites.go_back_returns" , { paths: [ ...paths.slice( 0 , 20 ) , ...returns > 20 ? [ "…" ] : [] ].join( ", " ) } ) );
		if ( !await Ask.show( Text.get( "sites.go_back" ) , text.join( " " ) , Text.get( "sites.go_back" ) , Text.get( "ask.no" ) ) ) return;
		await Transport.send( "sites.go_back" , { ...site , version } );
		Manage.said = Text.get( "sites.is_back" );
		history.back();
	},

	asked() {
		try {
			const kept = JSON.parse( localStorage.getItem( this.KEPT ) );
			return Fields.isObject( kept ) ? kept : {};
		} catch {
			return {};
		}
	},

	// allow asks before a lambda gets an end-to-end doc that can publish to a site, once for each.
	async allow( page , { publishes = [] } ) {
		const { id } = page.me;
		for ( const address of publishes ) {
			const said = this.asked();
			const own = Object.hasOwn( said , id ) && Array.isArray( said[ id ] ) ? said[ id ] : [];
			if ( own.includes( address ) ) continue;
			const text = Text.get( "sites.ask" , { app: page.app.name , address } );
			const isYes = await Ask.show( Text.get( "sites.ask_heading" ) , text , Text.get( "ask.allow" ) , Text.get( "ask.no" ) , { by: page } );
			if ( !isYes ) throw Docs.failure( 403 , "not_allowed" , "The person did not allow this to be published." );
			try {
				localStorage.setItem( this.KEPT , JSON.stringify( { ...said , [ id ]: [ ...own , address ] } ) );
			} catch {
				// Without a place to keep it, it is asked again.
			}
		}
	},
};
