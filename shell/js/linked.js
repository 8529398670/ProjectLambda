// Two instances that work together, for the owner: whom a link covers, and what it allows.
const Linked = {
	TICKS: [ "sees" , "shares" , "opens" , "counts" ],
	// What a tick is nothing without.
	NEEDS: { shares: "sees" , counts: "shares" },

	// cards are on the Instances screen once there are two of them.
	async cards() {
		const { items , instances , unknown } = await Transport.send( "links_between.list" );
		if ( unknown.length > 0 ) this.vouch( unknown ).catch( ( error ) => console.error( error ) );
		if ( instances.length < 2 ) return [];
		const rows = items.map( ( one ) => Build.row( {
			icon: "link-45deg",
			name: this.nameOf( one ),
			details: [ this.covers( one ) , this.allows( one ) ],
			problem: !one.works && Text.get( "linked.away" ),
			open: () => Manage.enter( () => this.edit( instances , one ) ),
		}));
		const add = Build.button( Text.get( "linked.add" ) , () => Manage.enter( () => this.edit( instances , null , items ) ) );
		return [ Build.card( Text.get( "linked.heading" ) , Build.line( Text.get( "linked.body" ) , "mb-3" ) , Build.rows( rows , "" ) , Build.buttons( add ) ) ];
	},

	nameOf( { sides } ) {
		return sides.map( ( { instance } ) => instance.name ).join( " – " );
	},

	covers( { sides } ) {
		return sides.map( ( { instance , people } ) => Text.get( "linked.covers" , { name: instance.name , people } ) ).join( " · " );
	},

	allows( one ) {
		return this.TICKS.filter( ( tick ) => one[ tick ] ).map( ( tick ) => Text.get( `linked.${tick}` ) ).join( " · " );
	},

	edit( instances , one , links = [] ) {
		const names = instances.map( ( { id , name } ) => [ id , name ] );
		const [ first , second ] = one ? one.sides.map( ( { instance } ) => instance.id ) : this.unlinked( instances , links );
		const picked = [ first , second ].map( ( id , at ) => ( { instance: id , groups: new Set( one?.sides[ at ].groups?.map( ( { id } ) => id ) ) } ) );
		const sides = Build.make( "div" , "" );
		const draw = () => sides.replaceChildren( ...picked.map( ( side , at ) => this.side( side , names , instances , Boolean( one ) , at , draw ) ) );
		draw();
		const on = Object.fromEntries( this.TICKS.map( ( tick ) => [ tick , one ? one[ tick ] : tick !== "counts" ] ) );
		const ticks = Build.make( "div" , "mb-3" );
		const drawTicks = () => ticks.replaceChildren( ...this.TICKS.flatMap( ( tick ) => {
			const check = Build.check( Text.get( `linked.${tick}` ) , on[ tick ] , ( isOn ) => {
				on[ tick ] = isOn;
				for ( const [ other , needs ] of Object.entries( this.NEEDS ) ) if ( !on[ needs ] ) on[ other ] = false;
				drawTicks();
			});
			const input = check.querySelector( "input" );
			input.name = tick;
			input.disabled = Boolean( this.NEEDS[ tick ] ) && !on[ this.NEEDS[ tick ] ];
			return [ check , Build.line( Text.get( `linked.${tick}_help` ) , "form-text mb-2" ) ];
		}));
		drawTicks();
		const role = Build.select( [ "viewer" , "user" ].map( ( role ) => [ role , PeopleList.roleName( role ) ] ) , one?.role ?? "user" );
		const input = () => {
			const [ from , to ] = picked.map( ( { instance , groups } ) => ( { instance , ...groups.size > 0 && { groups: [ ...groups ] } } ) );
			return { from , to , ...on , role: role.value };
		};
		const form = InstanceList.form( "" , Text.get( "linked.look" ) , async () => {
			const wanted = input();
			const seen = await Transport.send( "links_between.preview" , wanted );
			await Manage.enter( () => this.preview( wanted , seen ) );
		} , sides , ticks , Build.field( Text.get( "linked.role" ) , role , Text.get( "linked.role_help" ) ) );
		const end = one && Build.card( Text.get( "linked.end" ) , Build.line( Text.get( "linked.end_help" ) , "" ) , Build.buttons( Devices.button( "linked.end" , async () => {
			await Transport.send( "links_between.end" , { id: one.id } );
			Manage.leave( Text.get( "linked.ended" ) );
		})));
		const both = one?.both > 0 && Build.card( "" , Build.line( Text.get( "linked.both" , { count: one.both } ) ) );
		return [ one ? this.nameOf( one ) : Text.get( "linked.add" ) , form , both , end ];
	},

	// unlinked gives the first two that have no link yet.
	unlinked( instances , links ) {
		const has = ( one , other ) => links.some( ( { sides } ) => [ one , other ].every( ( id ) => sides.some( ( { instance } ) => instance.id === id ) ) );
		const ids = instances.map( ( { id } ) => id );
		for ( const one of ids ) for ( const other of ids ) if ( one !== other && !has( one , other ) ) return [ one , other ];
		return ids.slice( 0 , 2 );
	},

	// side has the instance and who of it is covered: everyone, or whoever is in one of the groups.
	side( side , names , instances , isKnown , at , draw ) {
		const which = Build.select( names , side.instance );
		which.disabled = isKnown;
		which.addEventListener( "change" , () => {
			side.instance = which.value;
			side.groups.clear();
			draw();
		});
		const { name , groups } = instances.find( ( { id } ) => id === side.instance ) ?? { name: "" , groups: [] };
		const only = groups.length > 0 && Build.make( "fieldset" , "mb-3",
			Build.make( "legend" , "form-label" , Text.get( "linked.only" , { name } ) ),
			...groups.map( ( group ) => Build.check( group.name , side.groups.has( group.id ) , ( isOn ) => { if ( isOn ) side.groups.add( group.id ); else side.groups.delete( group.id ); } ) ),
			Build.line( Text.get( "linked.only_help" ) , "form-text" ) );
		return Build.make( "div" , "" , Build.field( Text.get( at === 0 ? "linked.from" : "linked.to" ) , which ) , only );
	},

	preview( wanted , { sides , both } ) {
		const [ one , other ] = sides;
		const lines = [
			...[ [ one , other ] , [ other , one ] ].map( ( [ from , to ] ) => Text.get( "linked.gets_in" , { people: from.people , name: from.instance.name , into: to.instance.name } ) ),
			both > 0 && Text.get( "linked.both" , { count: both } ),
			...this.TICKS.map( ( tick ) => Text.get( wanted[ tick ] ? "linked.is_on" : "linked.is_off" , { what: Text.get( `linked.${tick}` ) } ) ),
			...wanted.counts ? [ [ one , other ] , [ other , one ] ].map( ( [ from , to ] ) => Text.get( "linked.opens_docs" , { docs: to.docs , name: to.instance.name , from: from.instance.name } ) ) : [],
			Text.get( "linked.browsers" ),
		];
		const save = Build.button( Text.get( "linked.save" ) , async () => {
			await Transport.send( "links_between.save" , wanted );
			await this.keepUp();
			Manage.leave( Text.get( "linked.saved" ) , 2 );
		} , "btn-primary" );
		return [ Text.get( "everyone.preview" ) , Build.card( "" , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , Build.buttons( save ) ) ];
	},

	// keepUp vouches for guests whom nobody knows yet where they are.
	async keepUp() {
		if ( !Shell.isOwner ) return;
		const { unknown } = await Transport.send( "links_between.list" );
		await this.vouch( unknown );
	},

	// vouch signs for those whom this browser knows from the other side, with the owner's account in the
	// instance. Anybody else stays somebody whom nobody has checked.
	async vouch( unknown ) {
		if ( unknown.length === 0 ) return;
		await Owner.open();
		if ( !Owner.isOpen ) return;
		const { items } = await Transport.send( "accounts.list" );
		for ( const own of items.filter( ( { is_over } ) => !is_over ) ) {
			const there = unknown.filter( ( { instance } ) => instance === own.instance.id );
			if ( there.length === 0 ) continue;
			const { me , ask } = await Sharing.open( await Page.openBare( own.id ) );
			const known = await Trust.anew( me , ask , there.map( ( { account } ) => account ) );
			const done = new Set();
			for ( const { account , person } of there ) {
				const one = known.get( account );
				if ( done.has( person ) || one.person !== person || !one.first || ![ "vouched" , "seen" ].includes( one.state ) ) continue;
				done.add( person );
				await Letting.trust( person , me , one.first );
			}
		}
	},
};
