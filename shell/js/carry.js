// Moving somebody to another instance, for the owner: what would happen, the start of it, and how
// far the moves are that have begun.
const Carry = {
	// How many shared docs the preview lists one by one.
	PICKS: 100,

	// of is the card for one person. While they are being moved, it says how far that is.
	async of( one ) {
		const [ { items } , { items: places } ] = await Promise.all( [ Transport.send( "carry.list" ) , Transport.send( "members.places" ) ] );
		const theirs = items.filter( ( { account , into } ) => [ account , into ].includes( one.id ) );
		if ( theirs.length > 0 ) return this.card( theirs , places );
		const others = places.filter( ( { id } ) => id !== one.instance.id );
		if ( others.length === 0 ) return null;
		const to = Build.select( others.map( ( { id , name } ) => [ id , name ] ) , others[ 0 ].id );
		const role = PeopleList.roles( "owner" , one.role );
		return InstanceList.form( Text.get( "carry.heading" ) , Text.get( "carry.look" ) , async () => {
			await Called.sure( null , [ one.id ] );
			const wanted = { account: one.id , to: to.value , role: role.value };
			await Manage.enter( () => this.preview( one , wanted , others.find( ( { id } ) => id === wanted.to ) ) );
		} , Build.line( Text.get( "carry.help" ) , "mb-3" ) , Build.field( Text.get( "instances.one" ) , to ) , Build.field( Text.get( "instances.role" ) , role ) );
	},

	// preview says what would go and what would not, and nothing has changed yet.
	async preview( one , wanted , place ) {
		wanted.picks = [];
		const body = Build.make( "div" );
		const show = async () => {
			const plan = await Transport.send( "carry.plan" , wanted );
			// Another look at it is of the same move.
			wanted.into = plan.into;
			body.replaceChildren( ...[ this.picks( plan , wanted , show ) , this.outcome( one , wanted , plan ) ].filter( Boolean ) );
		};
		await show();
		return [ Text.get( "carry.title" , { name: one.name , instance: place.name } ) , body ];
	},

	// picks has a line for everything that the person shares with others. It stays, unless the owner picks
	// something else.
	picks( { shared } , wanted , show ) {
		if ( shared.length === 0 ) return null;
		const byList = [ ...Map.groupBy( shared , ( { list } ) => list ).values() ];
		const set = ( lists , what ) => {
			wanted.picks = [ ...wanted.picks.filter( ( { list } ) => !lists.includes( list ) ) , ...lists.map( ( list ) => ( { list , what } ) ) ];
			return show();
		};
		const select = ( places , now , lists ) => {
			const pick = Build.select( places.map( ( what ) => [ what , Text.get( `carry.pick_${what}` ) ] ) , now );
			pick.addEventListener( "change" , () => { if ( pick.value !== "mixed" ) Screen.busy( pick , () => set( lists , pick.value ) ); } );
			return pick;
		};
		const fields = byList.slice( 0 , this.PICKS ).map( ( some ) => {
			const { list , group , with: others , what } = some[ 0 ];
			const docs = some.map( ( { collection , docs , names } ) => `${collection}: ${names.length > 0 ? names.join( ", " ) + ( docs > names.length ? " …" : "" ) : Text.get( "carry.docs" , { count: docs } )}` ).join( "; " );
			const label = group === null ? Text.get( "carry.shared_with" , { docs , names: others.join( ", " ) } ) : Text.get( "carry.shared_group" , { docs , name: group || Text.get( "history.something" ) } );
			return Build.field( label , select( group === null ? [ "stay" , "copy" , "go" ] : [ "stay" , "copy" ] , what , [ list ] ) );
		});
		const now = new Set( shared.map( ( { what } ) => what ) );
		const isSame = now.size === 1 && !now.has( "go" );
		const all = byList.length > 1 && Build.field( Text.get( "carry.pick_all" ) , select( [ ...isSame ? [] : [ "mixed" ] , "stay" , "copy" ] , isSame ? shared[ 0 ].what : "mixed" , byList.map( ( [ { list } ] ) => list ) ) );
		const more = byList.length > this.PICKS && Build.line( Text.get( "carry.pick_more" , { count: byList.length - this.PICKS } ) );
		return Build.card( Text.get( "carry.shared_heading" ) , Build.line( Text.get( "carry.shared_help" ) , "mb-3" ) , all , ...fields , more );
	},

	// outcome says what happens with what was picked, and starts it.
	outcome( one , wanted , plan ) {
		const sum = ( kind ) => plan.docs.reduce( ( all , part ) => all + part[ kind ] , 0 );
		const lines = [
			plan.is_new ? Text.get( "carry.new" , { role: PeopleList.roleName( wanted.role ) } ) : Text.get( "carry.there" ),
			Text.get( "carry.groups" ),
			plan.missing.length > 0 && Text.get( "carry.missing" , { names: plan.missing.join( ", " ) } ),
			plan.shared.some( ( { what } ) => what === "copy" ) && Text.get( "carry.copies" , { name: one.name } ),
			plan.shared.some( ( { what } ) => what === "go" ) && Text.get( "carry.goes" ),
			plan.schedules > 0 && Text.get( "carry.schedules" , { count: plan.schedules } ),
			sum( "browser" ) > 0 && Text.get( "carry.browser" , { count: sum( "browser" ) , name: one.name } ),
			Text.get( "carry.meanwhile" ),
		];
		const rows = plan.docs.map( ( { collection , host , browser } ) => Build.row( { icon: "collection" , name: collection , details: [ Text.get( "carry.docs" , { count: host + browser } ) ] } ) );
		const start = Build.button( Text.get( "carry.start" ) , async () => {
			await Owner.open();
			await this.begin( () => Carrying.start( wanted , plan ) );
			Manage.leave( Text.get( "carry.started" ) );
		} , "btn-primary" );
		return Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , Build.rows( rows , Text.get( "carry.no_docs" ) ) , Build.buttons( start ) );
	},

	// begin says so if it would not be as the preview said any more.
	async begin( work ) {
		try {
			await work();
		} catch ( error ) {
			if ( error.code !== "changed" ) throw error;
			throw new HostError( 409 , { code: "changed" , message: Text.get( "everyone.other_outcome" ) , source: "browser" } );
		}
	},

	// all is the card of every move, in the order in which they come.
	async all( places ) {
		const { items } = await Transport.send( "carry.list" );
		return items.length > 0 && this.card( items , places );
	},

	card( items , places ) {
		const nameOf = ( id ) => places.find( ( place ) => place.id === id )?.name ?? "";
		const rows = items.map( ( one ) => this.row( one , nameOf ) );
		return Build.card( Text.get( "carry.moves" ) , Build.rows( rows , "" ) );
	},

	row( { id , state , name , is_group , from , to , host , browser , problem , needs_signature , awaits_copies } , nameOf ) {
		const isPast = [ "switched" , "clearing" ].includes( state );
		const waits = state === "waiting";
		const left = host + browser;
		const details = [
			Text.get( "carry.way" , { from: nameOf( from ) , to: nameOf( to ) } ),
			waits && is_group ? Text.get( "carry.waits_group" ) : waits && browser === 0 && awaits_copies ? Text.get( "carry.waits_copies" , { name } ) : waits ? Text.get( browser > 0 ? "carry.waits" : "carry.waits_signature" , { count: browser , name } ) : Text.get( `carry.${state}` ),
			!isPast && !waits && left > 0 && Text.get( "carry.left" , { count: left } ),
		];
		const press = ( text , verb , said ) => Devices.button( text , async () => {
			await Transport.send( verb , { id } );
			Manage.leave( Text.get( said ) );
		});
		return Build.row( { icon: "people" , name , details , problem: problem && Text.get( "carry.problem" ) , buttons: [
			waits && ( browser > 0 || awaits_copies ) && !needs_signature && press( "carry.rest" , "carry.rest" , "carry.rest_done" ),
			!isPast && press( "carry.stop" , "carry.stop" , "carry.stopped" ),
		]});
	},
};
