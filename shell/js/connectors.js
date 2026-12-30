// Connecting Claude: a key of its own kind, for one app or for everything, and what to put into
// Claude for it.
const Connectors = {
	// The app and the account that the bar was opened in, as [ app , account ].
	wanted: null,

	start() {
		const link = document.getElementById( "bar-claude" );
		link.addEventListener( "click" , () => { this.wanted = this.here(); } );
	},

	here() {
		const page = Page.current;
		return page && !page.link ? [ page.app.id , page.me.id ] : null;
	},

	// follow has the bar lead to the app that is open. An app with its own address has the screen
	// for it elsewhere, which finds the rest in the address.
	follow() {
		const here = this.here();
		const link = document.getElementById( "bar-claude" );
		link.hidden = !here;
		link.search = Shell.main && here ? `?claude=${here.join( "." )}` : "";
	},

	// asked is the form for the app that somebody came from, if they did.
	async asked() {
		const given = new URLSearchParams( location.search ).get( "claude" )?.split( "." );
		const wanted = this.wanted ?? given;
		this.wanted = null;
		if ( given ) history.replaceState( history.state , "" , location.pathname );
		if ( !wanted ) return null;
		const [ heading , ...shown ] = await this.form( wanted );
		return Build.make( "section" , "" , Build.make( "h2" , "h5" , heading ) , ...shown );
	},

	async form( [ app , account ] = [] ) {
		const { accounts , unused_days: days , is_owner } = await Transport.send( "api_keys.choices" );
		await Called.hearOwn( accounts );
		const name = InstanceList.name( "" );
		const all = accounts.flatMap( ( one ) => one.apps.map( ( { id , name } ) => [ `${id}.${one.id}` , accounts.length > 1 ? `${name} · ${one.name} · ${one.instance}` : name ] ) );
		const kind = Build.select( [ ...all.length > 0 ? [ [ "app" , Text.get( "claude.one_app" ) ] ] : [] , [ "everything" , Text.get( "claude.everything" ) ] ] , all.length > 0 && app ? "app" : "everything" );
		const which = Build.select( all , all.some( ( [ id ] ) => id === `${app}.${account}` ) ? `${app}.${account}` : all[ 0 ]?.[ 0 ] );
		const forApp = Build.field( Text.get( "api_keys.app" ) , which );

		const chosen = new Set( accounts.map( ( { id } ) => id ) );
		const whom = Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( "api_keys.accounts" ) ) , ...accounts.map( ( one ) => Build.check( `${one.name} · ${one.instance}` , true , ( isOn ) => this.pick( chosen , one.id , isOn , draw ) ) ) );
		const apps = new Map( accounts.flatMap( ( one ) => one.apps ).map( ( one ) => [ one.id , one.name ] ) );
		const picked = new Set( apps.keys() );
		const what = Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( "claude.apps" ) ) , ...[ ...apps ].map( ( [ id , name ] ) => Build.check( name , true , ( isOn ) => this.pick( picked , id , isOn , draw ) ) ) );

		const ticks = ApiKeys.ticks();
		const these = Build.line( "" , "mb-3" );
		const opens = Build.select( [ "all" , "ticked" ].map( ( one ) => [ one , Text.get( `claude.opens_${one}` ) ] ) , "all" );
		let isOwner = false;
		const asOwner = Build.make( "div" , "mb-3" , Build.check( Text.get( "claude.as_owner" ) , false , ( isOn ) => { isOwner = isOn; } ) , Build.line( Text.get( "claude.as_owner_help" ) , "form-text" ) );

		// choice is what is on the screen now: the accounts, and those of their apps that it is for.
		const choice = () => {
			if ( kind.value === "app" ) {
				const [ app , account ] = which.value.split( "." );
				return { ids: [ account ] , isIn: ( { id } ) => id === app , asked: { app } };
			}
			const isAll = picked.size === apps.size;
			return { ids: [ ...chosen ] , isIn: ( { id } ) => picked.has( id ) , asked: { as_owner: isOwner , ...isAll ? {} : { apps: [ ...picked ] } } };
		};
		const reached = ( { ids , isIn } ) => accounts.filter( ( { id } ) => ids.includes( id ) ).map( ( one ) => ( { ...one , apps: one.apps.filter( isIn ) } ) );
		const draw = () => {
			const isApp = kind.value === "app";
			forApp.hidden = !isApp;
			whom.hidden = isApp || accounts.length < 2;
			what.hidden = isApp || apps.size < 2;
			asOwner.hidden = isApp || !is_owner;
			ticks.place.hidden = opens.value !== "ticked";
			these.hidden = opens.value !== "all" || !isApp && picked.size === apps.size;
			const there = new Map( reached( choice() ).flatMap( ( one ) => one.apps ).map( ( one ) => [ one.id , one ] ) );
			ticks.draw( [ ...there.values() ] );
			these.textContent = ApiKeys.named( [ ...there.values() ] );
		};
		for ( const one of [ kind , which , opens ] ) one.addEventListener( "change" , draw );
		draw();
		name.value = app ? apps.get( app ) ?? "" : "";

		const holder = Build.make( "div" );
		holder.append( InstanceList.form( "" , Text.get( "claude.connect" ) , async () => {
			const now = choice();
			const ticked = opens.value === "ticked" ? ticks.chosen() : {};
			const slug = kind.value === "app" && accounts.flatMap( ( one ) => one.apps ).find( now.isIn ).slug;
			// It goes into a line for a terminal.
			if ( slug && !/^[a-z0-9][a-z0-9_-]*$/u.test( slug ) ) throw Firsts.bad( "The host gave an app an address that is not right." );
			await Called.sureOwn( reached( now ) );
			const made = await ApiKeys.make( { connector: true , name: name.value , accounts: now.ids , ...now.asked , ...ticked } );
			const isWhole = kind.value !== "app" && !now.asked.apps && opens.value === "all";
			const isGranted = await ApiKeys.grant( made , reached( now ) , isWhole ? "all" : "ticked" , ticked );
			holder.replaceChildren( this.result( made , name.value , `${location.origin}/_host/mcp${slug ? `/${slug}` : ""}` , isGranted ) );
			holder.querySelector( "input" ).focus();
		},
			Build.line( Text.get( "claude.body" ) , "mb-3" ),
			Build.field( Text.get( "api_keys.name" ) , name , Text.get( "claude.name_help" ) ),
			Build.field( Text.get( "claude.for" ) , kind ),
			forApp,
			whom,
			what,
			Build.field( Text.get( "api_keys.opens" ) , opens , Text.get( "claude.opens_help" ) ),
			these,
			ticks.place,
			asOwner,
			Build.line( Text.get( "claude.lasts" , { count: days } ) , "mb-3" ),
		));
		return [ Text.get( "claude.connect" ) , holder ];
	},

	pick( set , id , isOn , draw ) {
		if ( isOn ) set.add( id ); else set.delete( id );
		draw();
	},

	// result shows what goes into Claude. The key can be seen only now.
	result( { key } , name , address , isGranted ) {
		const shown = ( label , text , help ) => {
			const field = Object.assign( Build.input( text ) , { readOnly: true } );
			field.classList.add( "shell-link" );
			field.addEventListener( "focus" , () => field.select() );
			const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , text , field ) , "btn-outline-secondary btn-sm" );
			copy.setAttribute( "aria-label" , `${Text.get( "account.copy" )}: ${label}` );
			return Build.make( "div" , "mb-3" , Build.field( label , field , help ) , copy );
		};
		// A name in the command that needs no care with quotes.
		const short = name.toLowerCase().replaceAll( /[^a-z0-9]+/gu , "-" ).replaceAll( /^-|-$/gu , "" ) || "host";
		const command = `claude mcp add --transport http ${short} ${address} --header "Authorization: Bearer ${key}"`;
		return Build.card( "",
			Build.line( Text.get( "claude.once" ) , "mb-3" ),
			!isGranted && Build.line( Text.get( "claude.not_granted" ) , "alert alert-warning mb-3" ),
			Build.line( Text.get( "claude.how" ) , "mb-3" ),
			shown( Text.get( "claude.address" ) , address ),
			shown( Text.get( "claude.header" ) , "Authorization" ),
			shown( Text.get( "claude.value" ) , `Bearer ${key}` ),
			shown( Text.get( "claude.command" ) , command , Text.get( "claude.command_help" ) ),
		);
	},
};
