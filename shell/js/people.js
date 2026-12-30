// The People screen: who is in an instance, the invites, who can open the apps, what removed people
// left, and the limits that everybody there has. Admins of an instance have it, not only the owner.
const PeopleList = {
	HEADING: "people.heading",

	// From the most to the least.
	ROLES: [ "owner" , "instance-admin" , "admin" , "user" , "viewer" ],

	// From how many people on there is a field to find one.
	MANY: 9,

	// The instance that is shown, for whoever manages several.
	instance: "",

	async show() {
		const { items: places } = await Transport.send( "members.places" );
		if ( places.length === 0 ) throw new HostError( 403 , { code: "not_allowed" , message: Text.get( "nothing.body" ) , source: "browser" } );
		await Called.hearPlaces( places );
		const place = places.find( ( { id } ) => id === this.instance ) ?? places[ 0 ];
		this.instance = place.id;
		const ask = ( verb ) => Transport.send( verb , { instance: place.id } );
		const [ members , invites , left , apps , limits , accounts ] = await Promise.all( [ ask( "members.list" ) , ask( "invites.list" ) , ask( "members.left" ) , ask( "app_rights.list" ) , ask( "instances.limits" ) , Transport.send( "accounts.list" ) ] );
		await Called.hear( place.id , [ ...members.items , ...apps.groups ] );
		// Without the keys here, only the invites and the fingerprint are missing.
		await Owner.open().catch( ( error ) => console.error( error ) );
		// An invite is made with one of one's own accounts there, and its key is sealed for that one.
		const own = accounts.items.find( ( { instance , is_over } ) => instance.id === place.id && !is_over );
		const [ people , services ] = [ false , true ].map( ( isService ) => members.items.filter( ( { is_service } ) => is_service === isService ) );
		return [
			places.length > 1 && this.choice( places , place ),
			this.members( people , { ...place , groups: apps.groups } , own ),
			Invites.card( invites.items , { ...place , groups: apps.groups } , own ),
			this.isAtLeast( place.role , "instance-admin" ) && ApiKeys.services( services , place ),
			this.isAtLeast( place.role , "instance-admin" ) && await Webhooks.card( place ),
			place.role === "owner" && await Hooks.card( place , accounts.items ),
			this.isAtLeast( place.role , "instance-admin" ) && place.role !== "owner" && !Shell.onlyApp && Build.card( Text.get( "sites.heading" ) , Build.line( Text.get( "sites.of_admin" ) , "" ) , Build.buttons( Build.button( Text.get( "sites.link" ) , () => Manage.goTo( Sites.PATH ) ) ) ),
			Build.card( Text.get( "schedules.heading" ) , Build.line( Text.get( "schedules.of_instance" ) , "" ) , Build.buttons( Build.button( Text.get( "schedules.link" ) , () => Manage.enter( async () => [ Text.get( "schedules.heading" ) , await Schedules.card( accounts.items , place.id ) ] ) ) ) ),
			left.items.length > 0 && this.left( left.items , people , place ),
			this.apps( apps.items , members.items , { ...place , groups: apps.groups } ),
			this.isAtLeast( place.role , "instance-admin" ) && Limits.card( Text.get( "limits.of_instance" ) , limits , async ( limits ) => {
				await Transport.send( "instances.set_limits" , { instance: place.id , limits } );
				Manage.tell( Text.get( "editor.saved" ) );
			}),
			place.role === "owner" && Owner.isOpen && Build.card( Text.get( "people.key_heading" ) , Build.line( Text.get( "people.key_help" ) , "mb-2" ) , Build.code( OwnerKey.ownFingerprint() ) ),
		];
	},

	isAtLeast( role , least ) {
		return this.ROLES.indexOf( role ) <= this.ROLES.indexOf( least );
	},

	roleName( role ) {
		return Text.get( `roles.${role.replace( "-" , "_" )}` );
	},

	// roles gives the choice of roles that somebody with `own` can give, up to `most`.
	roles( own , value , most = own ) {
		const can = this.ROLES.filter( ( role ) => role !== "owner" && this.isAtLeast( own , role ) && this.isAtLeast( most , role ) );
		return Build.select( can.map( ( role ) => [ role , this.roleName( role ) ] ) , value );
	},

	day( day ) {
		return new Date( `${day}T00:00` ).toLocaleDateString( [] , { dateStyle: "medium" } );
	},

	ending( { ends , is_over } ) {
		return ends && Text.get( is_over ? "people.ended" : "people.ends" , { day: this.day( ends ) } );
	},

	choice( places , { id } ) {
		const select = Build.select( places.map( ( one ) => [ one.id , one.name ] ) , id );
		select.setAttribute( "aria-label" , Text.get( "instances.one" ) );
		select.addEventListener( "change" , () => {
			this.instance = select.value;
			Shell.open();
		});
		return select;
	},

	members( members , place , own ) {
		const rows = members.map( ( one ) => Build.row( {
			icon: one.is_self ? "person-check" : "person",
			name: one.name,
			details: [ this.roleName( one.role ) , one.is_owner && one.role !== "owner" && Text.get( "people.of_owner" ) , one.used_at && Text.get( "people.used" , { time: Build.time( one.used_at ) } ) , !one.is_over && this.ending( one ) ],
			problem: one.is_over && this.ending( one ),
			open: () => Manage.enter( () => Person.show( one.id ) ),
		}));
		const find = Build.input( "" , "search" );
		find.classList.add( "mb-2" );
		find.placeholder = Text.get( "people.find" );
		find.setAttribute( "aria-label" , Text.get( "people.find" ) );
		find.addEventListener( "input" , () => {
			const words = find.value.trim().toLowerCase();
			for ( const [ at , row ] of rows.entries() ) row.hidden = !members[ at ].name.toLowerCase().includes( words );
		});
		const invite = own && Build.button( Text.get( "invites.make" ) , () => Manage.enter( () => Invites.form( place , own ) ) , "btn-primary" );
		return Build.card( place.name , members.length >= this.MANY && find , Build.rows( rows , "" ) , invite ? Build.buttons( invite ) : Build.line( Text.get( "invites.no_account" ) , "mt-3" ) );
	},

	// left has a line for each person who was removed and still has docs here.
	left( items , members , place ) {
		const heirs = members.filter( ( { role , is_over } ) => !is_over && this.isAtLeast( role , "user" ) );
		const parts = items.map( ( { account , name , docs , sealed , apps } ) => {
			const to = Build.select( heirs.map( ( { id , name } ) => [ id , name ] ) , heirs[ 0 ]?.id );
			const send = async ( goes ) => {
				const { left } = await Transport.send( "members.hand_over" , { instance: place.id , account , ...goes } );
				Manage.said = Text.get( left > 0 ? "people.some_left" : "people.passed" , { count: left } );
				await Shell.open();
			};
			const pass = Build.button( Text.get( "people.pass" ) , () => send( { to: to.value } ) , "btn-primary" );
			return Build.make( "div" , "shell-part-of",
				Build.make( "h3" , "h6" , name ),
				Build.line( Text.get( "people.left_docs" , { count: docs + sealed , apps: apps.map( ( one ) => `${one.name} (${one.docs})` ).join( ", " ) || "–" } ) , "" ),
				sealed > 0 && Build.line( Text.get( "people.left_sealed" , { count: sealed } ) , "mt-2" ),
				docs > 0 && Build.make( "div" , "mt-2" , Build.field( Text.get( "people.pass_to" ) , to ) ),
				Build.buttons( docs > 0 && pass , Devices.button( "people.to_trash" , () => send( { trash: true } ) ) ),
			);
		});
		return Build.card( Text.get( "people.left_heading" ) , ...parts );
	},

	apps( apps , members , place ) {
		const said = ( { is_limited , people , groups , off } ) => is_limited ? Text.get( groups.length > 0 ? "people.app_groups" : "people.app_chosen" , { count: people.length , groups: groups.length } ) : off.length > 0 ? Text.get( "people.app_but" , { count: off.length } ) : Text.get( "people.app_all" );
		const rows = apps.map( ( app ) => Build.row( { icon: "app" , name: app.name , details: [ said( app ) ] , open: () => Manage.enter( () => this.app( app , members , place ) ) } ) );
		return Build.card( Text.get( "people.apps" ) , Build.rows( rows , Text.get( "home.empty" ) ) );
	},

	// app shows who can open one. Everybody has a tick or none, and what is chosen above says what
	// holds for whoever comes later.
	app( app , members , place ) {
		const others = members.filter( ( { role } ) => !this.isAtLeast( role , "admin" ) );
		const can = new Set( others.map( ( { id } ) => id ).filter( ( id ) => !app.off.includes( id ) && ( !app.is_limited || app.people.includes( id ) ) ) );
		const later = Build.select( [ [ "all" , Text.get( "people.later_can" ) ] , [ "chosen" , Text.get( "people.later_cannot" ) ] ] , app.is_limited ? "chosen" : "all" );
		const ticks = others.map( ( { id , name } ) => Build.check( name , can.has( id ) , ( isOn ) => { if ( isOn ) can.add( id ); else can.delete( id ); } ) );
		const groups = this.groups( place.groups , app.groups );
		return [ app.name , InstanceList.form( Text.get( "people.who_opens" ) , Text.get( "editor.save" ) , async () => {
			const is_limited = later.value === "chosen";
			const rest = others.map( ( { id } ) => id ).filter( ( id ) => !can.has( id ) );
			await Transport.send( "app_rights.save" , { instance: place.id , app: app.id , is_limited , people: is_limited ? [ ...can ] : [] , groups: is_limited ? groups.chosen() : [] , off: is_limited ? [] : rest } );
			Manage.leave( Text.get( "editor.saved" ) );
		},
			Build.line( Text.get( "people.admins_can" ) , "mb-3" ),
			ticks.length > 0 ? Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( "people.heading" ) ) , ...ticks ) : Build.empty( Text.get( "people.nobody_else" ) ),
			Build.field( Text.get( "people.later" ) , later ),
			groups.field( "people.app_for" ),
		)];
	},

	// groups gives ticks for the groups of an instance.
	groups( all , chosen = [] ) {
		const on = new Set( chosen );
		const ticks = all.map( ( { id , name } ) => Build.check( name , on.has( id ) , ( isOn ) => { if ( isOn ) on.add( id ); else on.delete( id ); } ) );
		return {
			chosen: () => all.map( ( { id } ) => id ).filter( ( id ) => on.has( id ) ),
			field: ( text ) => ticks.length > 0 && Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( text ) ) , ...ticks ),
		};
	},

	// open goes to the screen, and into the page of one person if there is one.
	async open( instance , account ) {
		this.instance = instance;
		await Manage.goTo( "/_host/people" );
		if ( account ) await Manage.enter( () => Person.show( account ) );
	},
};

// The limits of an instance or of one person. An empty field takes what is usual.
const Limits = {
	GB: 1_000_000_000,
	SIZES: [ "storage" , "memory" ],
	KINDS: [ "storage" , "requests" , "running" , "queue" , "memory" , "cpu" ],

	card( heading , { limits , usual } , save ) {
		const fields = this.KINDS.map( ( kind ) => {
			const isSize = this.SIZES.includes( kind );
			const shown = ( value ) => value === null ? "" : String( isSize ? value / this.GB : value );
			const input = Object.assign( Build.input( shown( limits[ kind ] ) , "number" ) , { min: 0 , step: isSize ? "any" : 1 , placeholder: shown( usual[ kind ] ) } );
			return { kind , input , value: () => input.value === "" ? null : Math.round( Number( input.value ) * ( isSize ? this.GB : 1 ) ) };
		});
		return InstanceList.form( heading , Text.get( "editor.save" ) , () => save( Object.fromEntries( fields.map( ( { kind , value } ) => [ kind , value() ] ) ) ),
			Build.line( Text.get( "limits.help" ) , "mb-3" ),
			Build.make( "div" , "shell-filter" , ...fields.map( ( { kind , input } ) => Build.field( Text.get( `limits.${kind}` ) , input ) ) ),
		);
	},
};
