// Moving somebody to another instance, for the owner: what would happen, the start of it, and how
// far the moves are that have begun.
const Carry = {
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
		const plan = await Transport.send( "carry.plan" , wanted );
		const sum = ( kind ) => plan.docs.reduce( ( all , part ) => all + part[ kind ] , 0 );
		const lines = [
			plan.is_new ? Text.get( "carry.new" , { role: PeopleList.roleName( wanted.role ) } ) : Text.get( "carry.there" ),
			Text.get( "carry.groups" ),
			plan.missing.length > 0 && Text.get( "carry.missing" , { names: plan.missing.join( ", " ) } ),
			plan.stay > 0 && Text.get( "carry.stay" , { count: plan.stay } ),
			sum( "browser" ) > 0 && Text.get( "carry.browser" , { count: sum( "browser" ) , name: one.name } ),
			Text.get( "carry.meanwhile" ),
		];
		const rows = plan.docs.map( ( { collection , host , browser } ) => Build.row( { icon: "collection" , name: collection , details: [ Text.get( "carry.docs" , { count: host + browser } ) ] } ) );
		const start = Build.button( Text.get( "carry.start" ) , async () => {
			await Owner.open();
			try {
				await Carrying.start( wanted , plan );
			} catch ( error ) {
				if ( error.code !== "changed" ) throw error;
				throw new HostError( 409 , { code: "changed" , message: Text.get( "everyone.other_outcome" ) , source: "browser" } );
			}
			Manage.leave( Text.get( "carry.started" ) );
		} , "btn-primary" );
		return [
			Text.get( "carry.title" , { name: one.name , instance: place.name } ),
			Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , Build.rows( rows , Text.get( "carry.no_docs" ) ) , Build.buttons( start ) ),
		];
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

	row( { id , state , name , from , to , host , browser , problem , needs_signature } , nameOf ) {
		const isPast = [ "switched" , "clearing" ].includes( state );
		const waits = state === "waiting";
		const left = host + browser;
		const details = [
			Text.get( "carry.way" , { from: nameOf( from ) , to: nameOf( to ) } ),
			waits ? Text.get( browser > 0 ? "carry.waits" : "carry.waits_signature" , { count: browser , name } ) : Text.get( `carry.${state}` ),
			!isPast && !waits && left > 0 && Text.get( "carry.left" , { count: left } ),
		];
		const press = ( text , verb , said ) => Devices.button( text , async () => {
			await Transport.send( verb , { id } );
			Manage.leave( Text.get( said ) );
		});
		return Build.row( { icon: "people" , name , details , problem: problem && Text.get( "carry.problem" ) , buttons: [
			waits && browser > 0 && !needs_signature && press( "carry.rest" , "carry.rest" , "carry.rest_done" ),
			!isPast && press( "carry.stop" , "carry.stop" , "carry.stopped" ),
		]});
	},
};
