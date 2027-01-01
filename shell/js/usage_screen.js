// How much the apps of an instance are used, by whom, and what failed there. What anybody looked at
// is in none of it.
const AppUsage = {
	WAYS: {
		keys: "app_usage.keys",
		connectors: "app_usage.connectors",
		links: "app_usage.links",
		schedules: "app_usage.schedules",
		webhooks: "app_usage.webhooks",
	},
	KINDS: {
		page: "app_usage.kind_page",
		lambda: "app_usage.kind_lambda",
		collection: "app_usage.kind_collection",
	},

	// of is for one instance.
	async of( { id , name } ) {
		const { items , began } = await Transport.send( "app_usage.list" , { instance: id } );
		const cards = items.map( ( one ) => Build.card( one.name , ...this.lines( one ) ) );
		return [ Text.get( "app_usage.of" , { instance: name } ) , this.since( began ) , ...cards.length > 0 ? cards : [ Build.card( "" , Build.empty( Text.get( "home.empty" ) ) ) ] ];
	},

	// since says from when on it was counted, as long as that is not the whole time.
	since( began ) {
		return began && Date.now() - Date.parse( began ) < 90 * 24 * 60 * 60 * 1000 && Build.line( Text.get( "app_usage.since" , { day: this.day( began ) } ) , "small text-body-secondary mb-3" );
	},

	// day shows a day on which the host counted something. Its day can have begun before the one here.
	day( day ) {
		const now = new Date();
		const today = [ now.getFullYear() , now.getMonth() + 1 , now.getDate() ].map( ( part ) => String( part ).padStart( 2 , "0" ) ).join( "-" );
		return PeopleList.day( day > today ? today : day );
	},

	lines( { people_7 , people_30 , people_90 , last , pages , others , who } ) {
		const calls = ( text , { calls , errors } ) => Text.get( errors > 0 ? "app_usage.calls_errors" : "app_usage.calls" , { what: Text.get( text ) , calls , errors } );
		const ways = Object.entries( this.WAYS ).filter( ( [ way ] ) => others[ way ] ).map( ( [ way , text ] ) => Build.line( calls( text , others[ way ] ) , "" ) );
		return [
			Build.line( Text.get( "app_usage.people" , { week: people_7 , month: people_30 , quarter: people_90 } ) , "" ),
			Build.line( last ? Text.get( "app_usage.last" , { day: this.day( last ) } ) : Text.get( "app_usage.never" ) , "" ),
			pages.calls > 0 && Build.line( calls( "app_usage.pages" , pages ) , "" ),
			...ways,
			who.length > 0 && Build.more( Text.get( "app_usage.who" ) , Build.rows( who.map( ( { name , day } ) => Build.row( { icon: "person" , name , details: [ this.day( day ) ] } ) ) , "" ) ),
		];
	},

	// ofApp is the card on the screen of an app, with each instance that has it.
	async ofApp( app , instances ) {
		const found = await Promise.all( instances.map( async ( { id , name } ) => {
			const { items } = await Transport.send( "app_usage.list" , { instance: id } );
			const one = items.find( ( one ) => one.app === app );
			return one && Build.make( "div" , "shell-part-of" , instances.length > 1 && Build.make( "h3" , "h6" , name ) , ...this.lines( one ) );
		}));
		return found.some( Boolean ) && Build.card( Text.get( "app_usage.heading" ) , ...found );
	},

	// unused is what the owner could remove.
	async unused() {
		const { items } = await Transport.send( "app_usage.unused" );
		if ( items.length === 0 ) return null;
		const rows = items.map( ( { name , kind , instance , last } ) => Build.row( { icon: "moon" , name , details: [ [ Text.get( this.KINDS[ kind ] ) , instance?.name ].filter( Boolean ).join( " · " ) , last ? Text.get( "app_usage.used" , { day: this.day( last ) } ) : Text.get( "app_usage.never_used" ) ] } ) );
		return Build.card( Text.get( "app_usage.unused" ) , Build.line( Text.get( "app_usage.unused_help" ) , "mb-3" ) , Build.rows( rows , "" ) );
	},
};

// What failed in an instance, without what anybody wrote.
const ErrorList = {
	async of( { id , name } , request ) {
		const list = Build.make( "div" , "shell-rows" );
		const older = Build.button( Text.get( "logs.older" ) , () => this.read( id , list , older , request ) );
		await this.read( id , list , older , request );
		const isEmpty = list.childElementCount === 0;
		return [ Text.get( "errors_list.of" , { instance: name } ) , Build.card( "" , Build.line( Text.get( "errors_list.body" ) , "mb-3" ) , isEmpty ? Build.empty( Text.get( "errors_list.none" ) ) : list , Build.buttons( older ) ) ];
	},

	async read( instance , list , older , request ) {
		const { items , next } = await Transport.send( "errors.list" , { instance , ...request && { request } , ...older.dataset.next && { cursor: older.dataset.next } } );
		list.append( ...items.map( ( one ) => this.row( one ) ) );
		older.dataset.next = next ?? "";
		older.hidden = !next;
	},

	row( { request , at , app , piece , code , name , is_link , is_key } ) {
		const who = is_link ? Text.get( "errors_list.by_link" ) : is_key ? Text.get( "errors_list.by_key" , { name: name ?? "" } ) : name;
		return Build.row( { icon: "exclamation-circle" , name: Text.get( `errors.${code}` ) || code , details: [ [ code , app , piece ].filter( Boolean ).join( " · " ) , [ who , Build.time( at ) ].filter( Boolean ).join( " · " ) , request ] } );
	},

	// find opens what is known of one request. The owner has the whole log.
	async find( place , request ) {
		if ( !Shell.isOwner ) return Manage.enter( () => this.of( place , request ) );
		LogList.isTimes = false;
		LogList.wanted = { request , since: "all" };
		return Manage.goTo( "/_host/logs" );
	},
};
