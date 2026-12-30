// Schedules and triggers: one's own on the Jobs screen, and for admins those of everybody in an
// instance.
const Schedules = {
	// The ways to say when, in the order of the choice.
	KINDS: [ "hour" , "day" , "week" , "month" , "cron" , "once" , "changes" ],
	SMALL: "btn-outline-secondary btn-sm",

	// How long the picker waits for more before it asks for the next times, in milliseconds.
	PATIENCE: 300,

	// card lists one's own in all accounts, or with an instance those of everybody there.
	async card( accounts , instance ) {
		const { items } = await Transport.send( "my_schedules.list" , instance ? { instance } : {} );
		const add = !instance && accounts.some( ( { is_over } ) => !is_over ) && Build.button( Text.get( "schedules.add" ) , () => Manage.enter( () => this.form( accounts ) ) );
		const rows = items.map( ( one ) => this.row( one , accounts , instance ) );
		return Build.card( Text.get( "schedules.heading" ) , Build.line( Text.get( instance ? "schedules.of_instance" : "schedules.body" ) , "mb-3" ) , Build.rows( rows , Text.get( "schedules.none" ) ) , add && Build.buttons( add ) );
	},

	// Whether nothing more can be done with one here than to stop it.
	row( one , accounts , instance ) {
		const { id , account } = one;
		const about = { id , ...instance && { instance } };
		const act = ( text , verb , said ) => Build.button( Text.get( text ) , async () => {
			await Transport.send( `my_schedules.${verb}` , about );
			row.closest( ".card" ).replaceWith( await this.card( accounts , instance ) );
			Manage.tell( Text.get( said ) );
		} , this.SMALL );
		const remove = Devices.button( "schedules.delete" , async () => {
			await Transport.send( "my_schedules.delete" , about );
			if ( own && one.right ) await Granting.tellStopped( [ account ] , one.right.id , null , one.right.is_signed );
			row.closest( ".card" ).replaceWith( await this.card( accounts , instance ) );
		});
		const own = accounts.find( ( mine ) => mine.id === account );
		const row = Build.row( {
			icon: one.changes === undefined ? "clock" : "lightning",
			name: one.label ?? one.name,
			details: [
				`${this.when( one )} · ${one.lambda}`,
				one.next_at && Text.get( "schedules.next" , { time: Build.time( one.next_at ) } ),
				one.ran_at && Text.get( "schedules.ran" , { time: Build.time( one.ran_at ) } ),
				one.skipped_at && Text.get( "schedules.skipped" , { time: Build.time( one.skipped_at ) } ),
				[ one.app ?? Text.get( "schedules.no_app" ) , one.person ?? ( accounts.length > 1 && own && Switch.nameOf( own ) ) ].filter( Boolean ).join( " · " ),
			],
			problem: one.paused ? Text.get( `schedules.paused_${one.paused}` ) : this.isRefused( one ) && Text.get( "schedules.not_allowed" ),
			buttons: [
				this.isRefused( one ) && own && Build.button( Text.get( "schedules.allow" ) , async () => {
					await Granting.askAllowed( one );
					row.closest( ".card" ).replaceWith( await this.card( accounts , instance ) );
				} , this.SMALL ),
				!instance && act( "schedules.run" , "run" , "schedules.started" ),
				!one.paused && act( "schedules.pause" , "pause" , "editor.saved" ),
				one.paused && !instance && act( "schedules.resume" , "resume" , "editor.saved" ),
				one.by_person && !instance && own && Build.button( Text.get( "schedules.change" ) , () => Manage.enter( () => this.form( accounts , one ) ) , this.SMALL ),
				remove,
			],
		});
		return row;
	},

	// isRefused says whether a lambda still has to be allowed to add something.
	isRefused( { right } ) {
		return Boolean( right ) && !right.is_signed;
	},

	// when says in words when one runs.
	when( { cron , at , changes , zone } ) {
		if ( changes !== undefined ) return Text.get( "schedules.when_changes" , { collection: changes } );
		if ( at ) return Build.time( at );
		const { kind , minute , time , weekday , day } = this.read( cron );
		const words = { minute , time , day , weekday: weekday !== undefined && this.weekday( weekday ) };
		const said = kind === "cron" ? cron : Text.get( `schedules.when_${kind}` , words );
		return zone === this.zone() ? said : `${said} (${zone})`;
	},

	zone() {
		return Intl.DateTimeFormat().resolvedOptions().timeZone;
	},

	weekday( number ) {
		// The first of these days was a Sunday.
		return new Date( 2023 , 0 , 1 + number ).toLocaleDateString( [] , { weekday: "long" } );
	},

	// read finds the way of the picker for a text, or leaves it as it is.
	read( cron ) {
		const [ minute , hour , day , month , weekday ] = cron.split( " " );
		const isPlain = ( text ) => /^\d+$/.test( text );
		const own = { kind: "cron" , cron };
		if ( !isPlain( minute ) || month !== "*" ) return own;
		if ( hour === "*" ) return day === "*" && weekday === "*" ? { kind: "hour" , minute } : own;
		if ( !isPlain( hour ) ) return own;
		const time = `${hour.padStart( 2 , "0" )}:${minute.padStart( 2 , "0" )}`;
		if ( day === "*" && weekday === "*" ) return { kind: "day" , time };
		if ( day === "*" && isPlain( weekday ) ) return { kind: "week" , time , weekday: Number( weekday ) % 7 };
		if ( weekday === "*" && isPlain( day ) ) return { kind: "month" , time , day };
		return own;
	},

	// picker lets somebody say when. `value` gives that for the host, and `draw` hears which
	// collections there are.
	picker( one , zone ) {
		const start = one?.changes !== undefined ? { kind: "changes" } : one?.at ? { kind: "once" } : one ? this.read( one.cron ) : { kind: "day" };
		const kind = Build.select( this.KINDS.map( ( name ) => [ name , Text.get( `schedules.kind_${name}` ) ] ) , start.kind );
		const minute = Object.assign( Build.input( start.minute ?? "0" , "number" ) , { min: 0 , max: 59 , required: true } );
		const time = Object.assign( Build.input( start.time ?? "08:00" , "time" ) , { required: true } );
		const weekday = Build.select( [ 1 , 2 , 3 , 4 , 5 , 6 , 0 ].map( ( number ) => [ String( number ) , this.weekday( number ) ] ) , String( start.weekday ?? 1 ) );
		const day = Object.assign( Build.input( start.day ?? "1" , "number" ) , { min: 1 , max: 31 , required: true } );
		const cron = Object.assign( Build.input( one?.cron ?? "0 8 * * 1-5" ) , { required: true } );
		const later = one?.at ? new Date( one.at ) : new Date( Date.now() + 60 * 60 * 1000 );
		const local = new Date( later.getTime() - later.getTimezoneOffset() * 60_000 ).toISOString().slice( 0 , 16 );
		const once = Object.assign( Build.input( local , "datetime-local" ) , { required: true } );
		const collection = Build.select( [] , one?.changes ?? "" );
		const next = Build.line( "" , "small text-body-secondary mb-3" );
		next.setAttribute( "role" , "status" );
		const fields = {
			minute: Build.field( Text.get( "schedules.minute" ) , minute ),
			weekday: Build.field( Text.get( "schedules.weekday" ) , weekday ),
			day: Build.field( Text.get( "schedules.day" ) , day , Text.get( "schedules.day_help" ) ),
			time: Build.field( Text.get( "schedules.time" ) , time ),
			cron: Build.field( Text.get( "schedules.cron" ) , cron , Text.get( "schedules.cron_help" ) ),
			once: Build.field( Text.get( "schedules.once" ) , once ),
			collection: Build.field( Text.get( "schedules.collection" ) , collection , Text.get( "schedules.collection_help" ) ),
		};
		const SHOWN = { hour: [ "minute" ] , day: [ "time" ] , week: [ "weekday" , "time" ] , month: [ "day" , "time" ] , cron: [ "cron" ] , once: [ "once" ] , changes: [ "collection" ] };
		const value = () => {
			const [ hours , minutes ] = time.value.split( ":" ).map( Number );
			switch ( kind.value ) {
				case "hour": return { cron: `${minute.value} * * * *` };
				case "day": return { cron: `${minutes} ${hours} * * *` };
				case "week": return { cron: `${minutes} ${hours} * * ${weekday.value}` };
				case "month": return { cron: `${minutes} ${hours} ${day.value} * *` };
				case "cron": return { cron: cron.value.trim() };
				case "once": return { at: new Date( once.value ).toISOString() };
				default: return { changes: collection.value };
			}
		};
		let turn = 0;
		const place = Build.make( "div" , "" , Build.field( Text.get( "schedules.when" ) , kind ) , ...Object.values( fields ) , next );
		const look = async () => {
			const shown = SHOWN[ kind.value ];
			for ( const [ name , field ] of Object.entries( fields ) ) {
				field.hidden = !shown.includes( name );
				field.querySelector( "input, select" ).disabled = field.hidden;
			}
			const now = ++turn;
			next.textContent = "";
			if ( [ "once" , "changes" ].includes( kind.value ) || [ ...place.querySelectorAll( "input" ) ].some( ( input ) => !input.disabled && !input.checkValidity() ) ) return;
			await new Promise( ( resolve ) => { setTimeout( resolve , this.PATIENCE ); } );
			if ( now !== turn ) return;
			const said = await Transport.send( "my_schedules.times" , { ...value() , zone } ).then( ( { times } ) => times.length > 0 ? Text.get( "schedules.times" , { times: times.map( ( one ) => new Date( one ).toLocaleString( [] , { dateStyle: "medium" , timeStyle: "short" , timeZone: zone } ) ).join( " · " ) } ) : Text.get( "schedules.never" ) , ( error ) => error.message );
			if ( now === turn ) next.textContent = said;
		};
		place.addEventListener( "input" , look );
		look();
		const draw = ( names ) => {
			const { value } = collection;
			collection.replaceChildren( ...names.map( ( name ) => new Option( name , name ) ) );
			if ( names.includes( value ) ) collection.value = value;
		};
		return { place , value , draw };
	},

	// CAN is what a lambda can do with a collection, from the least to the most.
	CAN: [ "no" , "add" , "read" , "change" ],

	// chooser lets somebody pick an account, an app, a lambda of that and what it can do there. `one`
	// has what was picked before. `changed` hears which collections there are.
	async chooser( accounts , one , changed = () => {} ) {
		const open = accounts.filter( ( { is_over } ) => !is_over );
		await Called.hearOwn( open.map( ( { id , name , instance } ) => ( { id , name , instance: instance.name } ) ) );
		const account = Build.select( open.map( ( mine ) => [ mine.id , Switch.nameOf( mine ) ] ) , one?.account ?? open[ 0 ].id );
		const [ app , lambda ] = [ Build.select( [] ) , Build.select( [] ) ];
		app.required = lambda.required = true;
		const can = Build.make( "div" );
		const chosen = new Map( Object.entries( one?.collections ?? {} ) );
		let apps = [];
		const fill = ( select , options , value ) => {
			select.replaceChildren( ...options.map( ( [ id , text ] ) => new Option( text , id ) ) );
			if ( options.some( ( [ id ] ) => id === value ) ) select.value = value;
		};
		const reach = () => {
			const found = new Map( Object.entries( apps.find( ( { id } ) => id === app.value )?.collections ?? {} ) );
			const own = apps.find( ( { id } ) => id === app.value )?.lambdas.find( ( { name } ) => name === lambda.value )?.collections ?? {};
			for ( const [ name , does ] of Object.entries( own ) ) if ( found.get( name ) !== "change" ) found.set( name , does );
			return { found , own };
		};
		const drawCollections = ( isNew ) => {
			const { found , own } = reach();
			if ( isNew ) {
				chosen.clear();
				for ( const [ name , does ] of Object.entries( own ) ) chosen.set( name , does );
			}
			const fields = [ ...found ].map( ( [ name , most ] ) => {
				// Whoever can only read cannot add either.
				const kinds = this.CAN.filter( ( kind ) => most === "change" || kind === "no" || kind === most );
				const select = Build.select( kinds.map( ( kind ) => [ kind , Text.get( `schedules.can_${kind}` ) ] ) , kinds.includes( chosen.get( name ) ) ? chosen.get( name ) : "no" );
				select.addEventListener( "change" , () => chosen.set( name , select.value ) );
				return Build.field( name , select );
			});
			can.replaceChildren( ...fields.length > 0 ? [ Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( "schedules.can" ) ) , Build.line( Text.get( "schedules.can_help" ) , "form-text mb-2" ) , ...fields ) ] : [] );
			changed( [ ...found.keys() ] );
		};
		const drawLambdas = ( isNew ) => {
			const options = ( apps.find( ( { id } ) => id === app.value )?.lambdas ?? [] ).map( ( { name } ) => [ name , name ] );
			// It never runs another one by itself. Without a value the form is not sent.
			const isGone = !isNew && one && !options.some( ( [ name ] ) => name === one.lambda );
			if ( isGone ) options.unshift( [ "" , Text.get( "schedules.no_lambda" , { name: one.lambda } ) ] );
			fill( lambda , options , isNew ? undefined : isGone ? "" : one?.lambda );
			drawCollections( isNew );
		};
		const load = async ( isNew ) => {
			( { apps } = await Transport.send( "my_schedules.choices" , { account: account.value } ) );
			apps = apps.filter( ( { lambdas } ) => lambdas.length > 0 );
			const wanted = !isNew && ( one?.app_id ?? one?.app );
			const options = apps.map( ( { id , name } ) => [ id , name ] );
			if ( wanted && !apps.some( ( { id } ) => id === wanted ) ) options.unshift( [ wanted , Text.get( "schedules.no_app" ) ] );
			fill( app , options , wanted );
			drawLambdas( isNew );
		};
		account.addEventListener( "change" , () => load( true ) );
		app.addEventListener( "change" , () => drawLambdas( true ) );
		lambda.addEventListener( "change" , () => drawCollections( true ) );
		await load( !one );
		return {
			account,
			app,
			fields: [
				open.length > 1 && Build.field( Text.get( "switch.heading" ) , account ),
				Build.field( Text.get( "schedules.app" ) , app ),
				Build.field( Text.get( "schedules.lambda" ) , lambda ),
			],
			can,
			hasNone: () => apps.length === 0 && open.length === 1,
			value() {
				const { found } = reach();
				return { account: account.value , app: app.value , lambda: lambda.value , collections: Object.fromEntries( [ ...chosen ].filter( ( [ name , does ] ) => does !== "no" && found.has( name ) ) ) };
			},
		};
	},

	// form makes a schedule, or changes one that somebody made here.
	async form( accounts , one ) {
		const name = InstanceList.name( one?.name ?? "" );
		const input = Build.area( JSON.stringify( one?.input ?? {} , null , 2 ) , 4 );
		const zone = one?.zone ?? this.zone();
		const picker = this.picker( one , zone );
		const chooser = await this.chooser( accounts , one , picker.draw );
		const heading = Text.get( one ? "schedules.change" : "schedules.add" );
		if ( chooser.hasNone() ) return [ heading , Build.card( "" , Build.empty( Text.get( "schedules.no_lambdas" ) ) ) ];
		// Which one it is stays. Only a new one has another name, app or account.
		if ( one ) name.readOnly = chooser.account.disabled = chooser.app.disabled = true;
		return [ heading , InstanceList.form( "" , Text.get( "editor.save" ) , async () => {
			let given;
			try {
				given = JSON.parse( input.value.trim() || "{}" );
			} catch {
				throw new HostError( 400 , { code: "bad_input" , message: Text.get( "schedules.bad_input" ) , source: "browser" } );
			}
			const picked = chooser.value();
			await Called.sureOwn( [ { id: picked.account } ] );
			await Granting.allowAsked( await Transport.send( "my_schedules.save" , { ...picked , name: name.value , input: given , ...picker.value() , zone } ) , picked );
			Manage.leave( Text.get( "editor.saved" ) );
		},
			Build.field( Text.get( "schedules.name" ) , name ),
			...chooser.fields,
			picker.place,
			chooser.can,
			Build.more( Text.get( "schedules.more" ) , Build.field( Text.get( "schedules.input" ) , input , Text.get( "schedules.input_help" ) ) ),
		)];
	},
};
