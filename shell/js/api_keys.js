// Keys for scripts: the screen with one's own, and the card with those of a service account.
const ApiKeys = {
	HEADING: "api_keys.heading",
	isOwn: true,

	async show() {
		return [ await Connectors.asked() , Build.card( "" , Build.line( Text.get( "api_keys.body" ) , "" ) ) , await this.card() ];
	},

	// card lists the keys of whoever is here, or of a service account.
	async card( service ) {
		const whose = service ? { service } : {};
		const { items } = await Transport.send( "api_keys.list" , whose );
		// The browser that made one knows its name.
		for ( const one of items ) one.name = await Firsts.of( "names" , one.id ) ?? one.name;
		const make = Build.button( Text.get( "api_keys.make" ) , () => Manage.enter( () => this.form( whose ) ) , "btn-primary" );
		const claude = Build.button( Text.get( "claude.connect" ) , () => Manage.enter( () => Connectors.form() ) );
		return Build.card( service && Text.get( "api_keys.heading" ) , Build.rows( items.map( ( one ) => this.row( one , whose ) ) , Text.get( "api_keys.none" ) ) , Build.buttons( make , !service && claude ) , ...service ? [] : await this.strange( items ) );
	},

	// strange gives a warning for each account whose signed list has more than what the host shows, or a
	// list that nobody can prove.
	async strange( items ) {
		const names = new Map( items.map( ( { id , name } ) => [ id , name ] ) );
		try {
			await Owner.open();
			if ( !Owner.isOpen ) return [];
			const { accounts } = await Transport.send( "api_keys.choices" , {} );
			const found = await Promise.all( accounts.map( ( { id } ) => this.look( id , names ) ) );
			return found.filter( Boolean ).map( ( one ) => this.warning( one , names ) );
		} catch ( error ) {
			console.error( error );
			return [];
		}
	},

	// look says too if the host does not let this browser look. Without the host there is nothing to say.
	async look( account , names ) {
		try { return await Granting.look( account , names ); } catch ( error ) {
			console.error( error );
			return error instanceof HostError && Waiting.isLost( error ) ? null : { account , isMissing: true , ids: [] };
		}
	},

	warning( one , names ) {
		if ( one.isMissing ) return Build.line( Text.get( "api_keys.missing" ) , "alert alert-warning mt-3 mb-0" );
		const said = one.ids.map( ( id ) => names.get( id ) ?? one.lambdas?.get( id ) ?? id ).join( ", " );
		const button = ( text , work ) => Build.button( Text.get( text ) , async () => {
			await work();
			box.closest( ".card" ).replaceWith( await this.card() );
		} , "btn-outline-secondary btn-sm" );
		const takeOff = async () => { for ( const id of one.ids ) await Granting.stopped( [ one.account ] , id ); };
		const buttons = one.isProven
			? [ button( "api_keys.take_off" , takeOff ) ]
			: [ button( "api_keys.are_mine" , () => Granting.vouch( one , true ) ) , button( "api_keys.take_off" , () => Granting.vouch( one , false ) ) ];
		const text = one.isProven ? Text.get( "api_keys.unnamed" , { names: said } ) : Text.get( "api_keys.unproven" , { names: said } );
		const box = Build.make( "div" , "alert alert-warning mt-3 mb-0" , Build.line( text , "mb-2" ) , Build.buttons( ...buttons ) );
		return box;
	},

	row( one , whose ) {
		const ends = this.ending( one );
		const buttons = [
			// One for Claude has more time with each use.
			one.ends_at && ( !one.is_connector && !one.is_client || one.is_over ) && Build.button( Text.get( "api_keys.extend" ) , async () => {
				await Transport.send( "api_keys.extend" , { ...whose , id: one.id } );
				await this.again( row , whose );
				Manage.tell( Text.get( "editor.saved" ) );
			} , "btn-outline-secondary btn-sm" ),
			Devices.button( "api_keys.stop" , async () => {
				await Transport.send( "api_keys.stop" , { ...whose , id: one.id } );
				await Granting.tellStopped( whose.service || one.only_releases ? [] : one.accounts , one.id , "api_keys.stopped" );
				await this.again( row , whose );
			}),
		];
		const isLate = one.is_over || one.ends_soon;
		const row = Build.row( {
			icon: one.is_connector ? "stars" : one.is_client ? "box-arrow-up-right" : "key",
			name: one.name,
			details: [ one.is_connector && Text.get( one.as_owner ? "claude.kind_owner" : "claude.kind" ) , one.is_client && Text.get( "clients.kind" , { place: AllowClient.where( one ) } ) , one.only_releases && Text.get( "api_keys.only_releases" ) , one.used_at ? Text.get( "api_keys.used" , { time: Build.time( one.used_at ) } ) : Text.get( "api_keys.never_used" ) , !isLate && ends ],
			problem: isLate && ends,
			buttons,
		});
		return row;
	},

	ending( { ends_at , is_over , is_connector , is_client } ) {
		if ( !ends_at ) return Text.get( "api_keys.no_end" );
		if ( is_client && !is_over ) return Text.get( "clients.ends" , { time: Build.time( ends_at ) } );
		if ( is_connector && !is_over ) return Text.get( "claude.ends" , { time: Build.time( ends_at ) } );
		return Text.get( is_over ? "api_keys.ended" : "api_keys.ends" , { time: Build.time( ends_at ) } );
	},

	// again draws the card anew that a row is in.
	async again( row , { service } ) {
		row.closest( ".card" ).replaceWith( await this.card( service ) );
	},

	async form( whose ) {
		const { accounts , days , is_owner } = await Transport.send( "api_keys.choices" , whose );
		if ( !whose.service ) await Called.hearOwn( accounts );
		const name = InstanceList.name( "" );
		const chosen = new Set( accounts.length === 1 ? [ accounts[ 0 ].id ] : [] );
		const ticks = this.ticks();
		const apps = Build.select( [ [ "" , "" ] ] );
		const KINDS = [ "all" , "app" , "ticked" , ...is_owner && !whose.service ? [ "releases" ] : [] ];
		const kind = Build.select( KINDS.map( ( one ) => [ one , Text.get( `api_keys.opens_${one}` ) ] ) , "all" );
		const forApp = Build.field( Text.get( "api_keys.app" ) , apps );
		const these = Build.line( "" , "mb-3" );
		const draw = () => {
			const there = new Map( accounts.filter( ( { id } ) => chosen.has( id ) ).flatMap( ( account ) => account.apps ).map( ( app ) => [ app.id , app ] ) );
			const { value } = apps;
			apps.replaceChildren( ...[ ...there.values() ].map( ( app ) => new Option( app.name , app.id ) ) );
			if ( there.has( value ) ) apps.value = value;
			ticks.draw( [ ...there.values() ] );
			forApp.hidden = these.hidden = kind.value !== "app";
			these.textContent = this.named( [ ...there.values() ].filter( ( { id } ) => id === apps.value ) );
			ticks.place.hidden = kind.value !== "ticked";
		};
		const whom = accounts.map( ( one ) => Build.check( `${one.name} · ${one.instance}` , false , ( isOn ) => {
			if ( isOn ) chosen.add( one.id ); else chosen.delete( one.id );
			draw();
		}));
		for ( const one of [ kind , apps ] ) one.addEventListener( "change" , draw );
		draw();
		const last = Build.select( [ [ "usual" , Text.get( "invites.days" , { count: days } ) ] , [ "day" , Text.get( "api_keys.until_day" ) ] , [ "never" , Text.get( "api_keys.no_end" ) ] ] , "usual" );
		const day = Object.assign( Build.input( "" , "date" ) , { required: true , disabled: true } );
		const forDay = Build.field( Text.get( "api_keys.last_day" ) , day );
		forDay.hidden = true;
		last.addEventListener( "change" , () => { forDay.hidden = day.disabled = last.value !== "day"; } );
		const holder = Build.make( "div" );
		holder.append( InstanceList.form( "" , Text.get( "api_keys.make" ) , async () => {
			const opens = { all: {} , app: { app: apps.value } , ticked: ticks.chosen() , releases: { only_releases: true } }[ kind.value ];
			const ends = { usual: {} , day: { ends: day.value } , never: { ends: "never" } }[ last.value ];
			if ( !whose.service ) await Called.sureOwn( accounts.filter( ( { id } ) => chosen.has( id ) ) );
			const made = await this.make( { ...whose , ...opens , ...ends , name: name.value , accounts: [ ...chosen ] } );
			const isGranted = whose.service || kind.value === "releases" || await this.grant( made , accounts.filter( ( { id } ) => chosen.has( id ) ) , kind.value , opens );
			holder.replaceChildren( this.result( made , isGranted ) );
		},
			Build.field( Text.get( "api_keys.name" ) , name , Text.get( "api_keys.name_help" ) ),
			accounts.length > 1 && Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( "api_keys.accounts" ) ) , ...whom ),
			Build.field( Text.get( "api_keys.opens" ) , kind , Text.get( whose.service ? "api_keys.opens_service" : "api_keys.opens_help" ) ),
			Build.line( Text.get( "api_keys.passes" ) , "mb-3" ),
			forApp,
			these,
			ticks.place,
			Build.field( Text.get( "invites.lasts" ) , last ),
			forDay,
		));
		return [ Text.get( "api_keys.make" ) , holder ];
	},

	// make asks for a key. Its secret is made here, and the host gets only the hash of it.
	async make( input ) {
		const secret = Crypt.random( 32 );
		const { start , ...made } = await Transport.send( "api_keys.make" , { ...input , hash: Crypt.base64( Crypt.hash( null , secret ) ) } );
		const key = `${start}.${Crypt.base64( secret )}`;
		Crypt.wipe( secret );
		// More parts would put a secret of the host in the place of this one. It can go into a line for a
		// terminal, so nothing in it may mean something there.
		const [ scope ] = start.split( "." );
		if ( !ListText.isId( made.id ) || !/^[A-Za-z0-9_-]+$/u.test( scope ) || start !== `${scope}.${made.id}` ) throw Firsts.bad( "The host gave a key that is not right." );
		if ( input.name ) await Firsts.keep( "names" , made.id , input.name );
		return { ...made , key };
	},

	// grant signs what a new key can open, and says whether this browser could do that. A key that
	// could not get what it was made for is stopped again.
	async grant( { id , key } , accounts , kind , { app: only , collections: ticked } ) {
		try {
			await Owner.open();
			if ( !Owner.isOpen ) return false;
			for ( const account of accounts ) {
				const opens = {};
				for ( const [ name , writes ] of account.apps.filter( ( app ) => !only || app.id === only ).flatMap( ( app ) => Object.entries( app.collections ) ) ) {
					if ( !ticked || Object.hasOwn( ticked , name ) ) opens[ name ] = opens[ name ] || writes && ( !ticked || ticked[ name ] );
				}
				await Granting.grant( account.id , key , opens , kind === "all" );
			}
			return true;
		} catch ( error ) {
			await Transport.send( "api_keys.stop" , { id } );
			await Granting.stopped( accounts.map( ( account ) => account.id ) , id );
			throw error;
		}
	},

	// named says which collections some apps use. The host says that, so the person has to see it before a
	// key gets them.
	named( apps ) {
		const all = new Map();
		for ( const [ name , writes ] of apps.flatMap( ( app ) => Object.entries( app.collections ) ) ) all.set( name , writes || all.get( name ) === true );
		if ( all.size === 0 ) return Text.get( "api_keys.opens_none" );
		const shown = [ ...all ].sort( ( [ one ] , [ other ] ) => one < other ? -1 : 1 ).map( ( [ name , writes ] ) => `${name} (${Text.get( writes ? "api_keys.can_write" : "api_keys.can_read" )})` );
		return Text.get( "api_keys.opens_these" , { names: shown.join( ", " ) } );
	},

	// ticks lets somebody pick collections and lambdas. What was picked stays while others are drawn.
	ticks() {
		const place = Build.make( "div" );
		const [ collections , lambdas ] = [ new Map() , new Set() ];
		let there = { collections: new Map() , lambdas: new Set() };
		const draw = ( apps ) => {
			there = { collections: new Map() , lambdas: new Set( apps.flatMap( ( app ) => app.lambdas ) ) };
			for ( const [ name , writes ] of apps.flatMap( ( app ) => Object.entries( app.collections ) ) ) there.collections.set( name , writes || there.collections.get( name ) === true );
			const fields = [ ...there.collections ].map( ( [ name , writes ] ) => {
				const kinds = [ "no" , "read" , ...writes ? [ "write" ] : [] ];
				const select = Build.select( kinds.map( ( one ) => [ one , Text.get( `api_keys.can_${one}` ) ] ) , collections.get( name ) ?? "no" );
				select.addEventListener( "change" , () => collections.set( name , select.value ) );
				return Build.field( name , select );
			});
			const runs = [ ...there.lambdas ].sort().map( ( name ) => Build.check( name , lambdas.has( name ) , ( isOn ) => { if ( isOn ) lambdas.add( name ); else lambdas.delete( name ); } ) );
			const part = ( heading , inside ) => inside.length > 0 && Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( heading ) ) , ...inside );
			place.replaceChildren( ...[ part( "collections.heading" , fields ) , part( "api_keys.lambdas" , runs ) ].filter( Boolean ) );
		};
		const chosen = () => ( {
			collections: Object.fromEntries( [ ...collections ].filter( ( [ name , can ] ) => can !== "no" && there.collections.has( name ) ).map( ( [ name , can ] ) => [ name , can === "write" ] ) ),
			lambdas: [ ...lambdas ].filter( ( name ) => there.lambdas.has( name ) ),
		});
		return { place , draw , chosen };
	},

	// result shows a key the only time that it can be seen.
	result( { key , ends_at } , isGranted ) {
		const shown = ( text ) => {
			const field = Object.assign( Build.input( text ) , { readOnly: true } );
			field.classList.add( "shell-link" );
			field.addEventListener( "focus" , () => field.select() );
			return field;
		};
		const [ field , address ] = [ shown( key ) , shown( location.origin ) ];
		// What the library for scripts and the command take.
		const [ fingerprint , file ] = [ Crypt.fingerprint( Transport.hostKey() ) , shown( "" ) ];
		file.value = JSON.stringify( { address: location.origin , fingerprint , key } );
		const copyFile = Build.button( Text.get( "api_keys.copy_file" ) , () => Screen.copy( copyFile , file.value , file ) );
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , key , field ) , "btn-primary" );
		return Build.card( "" , Build.line( Text.get( "api_keys.once" ) , "mb-3" ) , !isGranted && Build.line( Text.get( "api_keys.not_granted" ) , "alert alert-warning mb-3" ) , Build.field( Text.get( "api_keys.key" ) , field , this.ending( { ends_at } ) ) , Build.field( Text.get( "api_keys.address" ) , address , Text.get( "api_keys.address_help" ) ) , Build.field( Text.get( "api_keys.file" ) , file , Text.get( "api_keys.file_help" ) ) , Build.buttons( copy , copyFile ) );
	},

	// serviceForm makes an account for a script, which nobody can sign in to.
	serviceForm( place ) {
		const [ name , role ] = [ InstanceList.name( "" ) , PeopleList.roles( place.role , "user" ) ];
		return [ Text.get( "robots.make" ) , InstanceList.form( "" , Text.get( "robots.make" ) , async () => {
			await Transport.send( "service_accounts.make" , { instance: place.id , name: name.value , role: role.value } );
			Manage.leave( Text.get( "robots.made" ) );
		} , Build.line( Text.get( "robots.body" ) , "mb-3" ) , Build.field( Text.get( "apps.name" ) , name ) , Build.field( Text.get( "instances.role" ) , role ) ) ];
	},

	// services is the card with those of an instance.
	services( all , place ) {
		const rows = all.map( ( one ) => Build.row( { icon: "robot" , name: one.name , details: [ PeopleList.roleName( one.role ) , !one.is_over && PeopleList.ending( one ) ] , problem: one.is_over && PeopleList.ending( one ) , open: () => Manage.enter( () => Person.show( one.id ) ) } ) );
		const make = Build.button( Text.get( "robots.make" ) , () => Manage.enter( () => this.serviceForm( place ) ) );
		return Build.card( Text.get( "robots.heading" ) , Build.rows( rows , Text.get( "robots.none" ) ) , Build.buttons( make ) );
	},
};
