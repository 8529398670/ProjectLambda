// Accounts and keys at other services, such as Google: what is connected, and the question that
// comes before something is. A page only leads here, so that the person answers the host and not
// the page.
const Services = {
	HEADING: "services.heading",
	PATH: "/_host/services",
	isOwn: true,

	// verbs of a page.
	VERBS: new Set( [ "services.connect" , "services.disconnect" ] ),

	// answer is for a page. To connect, it opens the screen with the question, which leads back to
	// the view that is open now.
	async answer( page , { verb , input } ) {
		const known = await Page.send( page , { verb: "services.list" , input: {} } );
		if ( known.error ) return known;
		const one = known.result.items.find( ( { service } ) => service === input?.service );
		if ( !one ) return Transport.failed( 403 , "not_listed" , "No lambda of this page lists this service under accounts." );
		if ( !one.is_known ) return Transport.failed( 404 , "not_found" , "This host has no such service." );
		const isDone = verb === "services.connect" && one.is_connected;
		if ( !isDone ) {
			const view = location.origin + Page.pathOf( page , page.view );
			const about = new URLSearchParams( { [ verb.split( "." )[ 1 ] ]: one.service , account: page.me.id , app: page.app.id , view } );
			location.assign( `${Shell.main}${this.PATH}#${about}` );
		}
		return { status: 200 , request_id: Transport.newId() , result: { is_connected: isDone } };
	},

	async show() {
		const about = new URLSearchParams( location.hash.slice( 1 ) );
		const known = await Transport.send( "connected.list" );
		const wanted = about.get( "connect" ) ?? about.get( "disconnect" );
		const one = wanted && known.items.find( ( { service , account } ) => service === wanted && account === about.get( "account" ) );
		if ( one ) return [ this.question( one , about ) ].flat();
		if ( wanted ) return [ this.said( "services.nothing" ) ];
		const shown = known.items.filter( ( one ) => one.at || one.apps.length > 0 );
		return [
			Build.card( "" , Build.line( Text.get( "services.body" ) , "" ) ),
			Build.card( "" , Build.rows( shown.map( ( one ) => this.row( one , known.items ) ) , Text.get( "services.none" ) ) ),
			Shell.isOwner && this.forOwner( known.back ),
		];
	},

	said( name , values , ...more ) {
		return Build.card( "" , Build.line( Text.get( name , values ) , more.length > 0 ? "mb-3" : "mb-0" ) , ...more );
	},

	// forOwner shows the address that goes into the settings at a service.
	forOwner( back ) {
		const field = Object.assign( Build.input( back ) , { readOnly: true } );
		field.addEventListener( "focus" , () => field.select() );
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , back , field ) , "btn-outline-secondary btn-sm" );
		return Build.card( "" , Build.field( Text.get( "services.back" ) , field , Text.get( "services.back_help" ) ) , copy );
	},

	row( one , all ) {
		const names = ( apps ) => apps.map( ( { name } ) => name ).join( ", " );
		const allowed = one.apps.filter( ( app ) => app.is_allowed );
		const hasMany = new Set( all.map( ( { account } ) => account ) ).size > 1;
		const states = {
			own: () => Text.get( one.kind === "key" ? "services.own_key" : "services.connected" , { time: Build.time( one.at ) } ),
			instance: () => Text.get( "services.instance_key" , { instance: one.instance } ),
			host: () => Text.get( "services.host_key" ),
		};
		return Build.row( {
			icon: one.kind === "key" ? "key" : "box-arrow-up-right",
			name: one.name,
			details: [
				hasMany && `${one.account_name} · ${one.instance}`,
				one.level && !one.is_broken ? states[ one.level ]() : !one.is_broken && Text.get( "services.not_connected" ),
				one.at && allowed.length > 0 && Text.get( "services.used_by" , { apps: names( allowed ) } ),
				!one.at && Text.get( "services.wanted_by" , { apps: names( one.apps ) } ),
			],
			problem: one.is_broken && Text.get( "services.broken" ),
			buttons: [
				one.kind === "key" && Build.button( Text.get( one.at ? "services.change_key" : "services.add_key" ) , () => Manage.enter( () => [ one.name , this.keyForm( one , { done: () => this.back() } ) ] ) , "btn-outline-secondary btn-sm" ),
				one.kind === "sign_in" && one.at && Build.button( Text.get( "services.again" ) , () => this.begin( one , {} ) , "btn-outline-secondary btn-sm" ),
				one.at && Devices.button( "services.disconnect" , async () => {
					await Transport.send( "connected.remove" , { account: one.account , service: one.service } );
					Manage.said = Text.get( "services.disconnected" , { name: one.name } );
					await Manage.open( this.PATH , () => false );
				}),
			],
		});
	},

	back() {
		Manage.said = Text.get( "editor.saved" );
		history.back();
	},

	// begin leaves for the service, which leads back to /_host/connected.
	async begin( { service , account } , { app , view = this.PATH } ) {
		const { address } = await Transport.send( "connected.begin" , { service , account , view , ...app && { app } } );
		location.assign( address );
	},

	// question is what an app led here for.
	question( one , about ) {
		const app = one.apps.find( ( { id } ) => id === about.get( "app" ) );
		// Only the host knows whether an address is one of its own, so it is not followed before.
		const view = about.get( "view" ) ?? this.PATH;
		const leave = () => history.back();
		if ( !app ) return this.said( "services.nothing" );
		const names = { app: app.name , name: one.name };
		const no = Build.button( Text.get( "ask.no" ) , leave );
		if ( about.has( "disconnect" ) ) {
			const yes = Build.button( Text.get( "services.disconnect" ) , async () => {
				await Transport.send( "connected.remove" , { account: one.account , service: one.service , app: app.id } );
				leave();
			} , "btn-primary" );
			return this.said( "services.stop" , names , Build.buttons( yes , no ) );
		}
		const isMissing = app.wants.some( ( want ) => !one.can?.includes( want ) );
		const lines = [
			Build.line( Text.get( "services.reaches" , { app: app.name , hosts: app.hosts.join( ", " ) } ) , "mb-3" ),
			app.wants.length > 0 && Build.more( Text.get( "services.wants" ) , ...app.wants.map( ( want ) => Build.line( want , "mb-1 text-break" ) ) ),
		];
		if ( one.kind === "key" ) {
			if ( !one.at ) return [ this.said( "services.key_wanted" , names , ...lines ) , this.keyForm( one , { app: app.id , done: leave } ) ];
		} else if ( !one.at || one.is_broken || isMissing ) {
			const yes = Build.button( Text.get( "services.connect" , names ) , () => this.begin( one , { app: app.id , view } ) , "btn-primary" );
			return this.said( "services.wanted" , names , ...lines , Build.buttons( yes , no ) );
		}
		const yes = Build.button( Text.get( "ask.allow" ) , async () => {
			await Transport.send( "connected.allow" , { account: one.account , service: one.service , app: app.id } );
			leave();
		} , "btn-primary" );
		return this.said( "services.wanted" , names , ...lines , Build.buttons( yes , no ) );
	},

	// keyForm takes a key. What is there already is never shown.
	keyForm( one , { app , done } ) {
		const inputs = one.fields.map( ( { field , name } ) => {
			const input = Object.assign( Build.input( "" , "password" ) , { required: true , autocomplete: "off" } );
			return { field , input , shown: Build.field( name || Text.get( "services.key" ) , input ) };
		});
		const most = Object.assign( Build.input( one.a_day ?? "" , "number" ) , { min: 1 , step: 1 } );
		const place = one.get_it_at && Object.assign( Build.make( "a" , "d-inline-block mb-3 text-break" , Text.get( "services.get_key" , { name: one.name } ) ) , { href: one.get_it_at , target: "_blank" , rel: "noopener noreferrer" } );
		return InstanceList.form( "" , Text.get( "editor.save" ) , async () => {
			const values = Object.fromEntries( inputs.map( ( { field , input } ) => [ field , input.value ] ) );
			await Transport.send( "connected.save_key" , { account: one.account , service: one.service , values , ...app && { app } , ...most.value && { a_day: Number( most.value ) } } );
			await done();
		} , place , ...inputs.map( ( { shown } ) => shown ) , Build.field( Text.get( "services.a_day" ) , most , Text.get( "services.a_day_help" ) ) );
	},
};

// Where a service leads back to, with a code that only the host can use.
const Connected = {
	HEADING: "services.heading",
	isOwn: true,

	async show() {
		const given = new URLSearchParams( location.search );
		// Neither stays in the history, and loading this again does nothing.
		history.replaceState( history.state , "" , location.pathname );
		const [ state , code ] = [ given.get( "state" ) , given.get( "code" ) ];
		if ( !state ) return [ this.over() ];
		let done;
		try {
			done = await Transport.send( "connected.finish" , { state , ...code && { code } } );
		} catch ( error ) {
			if ( error.code === "not_found" ) return [ this.over() ];
			throw error;
		}
		const leave = () => location.replace( done.view );
		if ( done.is_connected && done.missing.length === 0 ) {
			leave();
			return [ Services.said( "services.done" , { name: done.name } ) ];
		}
		const on = Build.buttons( Build.button( Text.get( "services.go_back" ) , leave , "btn-primary" ) );
		if ( !done.is_connected ) return [ Services.said( "services.refused" , { name: done.name } , on ) ];
		return [ Services.said( "services.less" , { name: done.name } , ...done.missing.map( ( want ) => Build.line( want , "mb-1 text-break" ) ) , on ) ];
	},

	over() {
		return Services.said( "services.over" , {} , Build.buttons( Build.button( Text.get( "services.heading" ) , () => location.replace( Services.PATH ) , "btn-primary" ) ) );
	},
};
