// Merging an instance into another one, for the owner. It is many moves, one after the other: first
// the groups, with everybody here as a group of its own there, and then each person. Whatever went
// already is not here any more, so starting it again goes on with what is left.
const InstanceMerge = {
	// of is the card on the page of an instance. The owner has to be in the other one.
	of( one , instances , accounts ) {
		const others = instances.filter( ( { id } ) => id !== one.id && accounts.some( ( { instance } ) => instance.id === id ) );
		if ( others.length === 0 ) return null;
		const into = Build.select( others.map( ( { id , name } ) => [ id , name ] ) , others[ 0 ].id );
		return InstanceList.form( Text.get( "instance_merge.heading" ) , Text.get( "carry.look" ) , () => Manage.enter( () => this.preview( one , others.find( ( { id } ) => id === into.value ) ) ),
			Build.line( Text.get( "instance_merge.help" , { name: one.name } ) , "mb-3" ) , Build.field( Text.get( "instance_merge.into" ) , into ) );
	},

	// what gives all that still has to go from one instance.
	async what( from ) {
		const [ { items: groups , everyone } , { items: people } , { items: moves } ] = await Promise.all( [ Transport.send( "carry.groups" , { instance: from } ) , Transport.send( "everyone.list" , { instance: from , sort: "name" , limit: Union.MOST } ) , Transport.send( "carry.list" ) ] );
		const moving = new Set( moves.map( ( { account } ) => account ) );
		const places = people.filter( ( { is_service } ) => !is_service ).flatMap( ( one ) => one.places.filter( ( { instance } ) => instance?.id === from ).map( ( place ) => ( { ...place , is_owner: one.is_owner } ) ) );
		return {
			groups: [ ...everyone ? [ everyone ] : [] , ...groups.map( ( { id } ) => id ) ].filter( ( id ) => !moving.has( id ) ),
			// Whoever carries the groups goes last.
			people: places.filter( ( { account } ) => !moving.has( account ) ).sort( ( one , other ) => one.is_owner - other.is_owner ),
		};
	},

	async preview( from , into ) {
		const { groups , people } = await this.what( from.id );
		await Called.sure( null , [ ...groups , ...people.map( ( { account } ) => account ) ] );
		const say = { name: from.name , into: into.name };
		const apps = from.apps.filter( ( { id } ) => !into.apps.some( ( one ) => one.id === id ) ).map( ( { name } ) => name );
		const collections = from.collections.filter( ( name ) => !into.collections.includes( name ) );
		const lines = [
			Text.get( "instance_merge.goes" , { ...say , docs: from.docs , people: people.length } ),
			Text.get( "instance_merge.group" , say ),
			Text.get( "instance_merge.roles" , say ),
			Text.get( "instance_merge.single" ),
			collections.length > 0 && Text.get( "carry.missing" , { names: collections.join( ", " ) } ),
			apps.length > 0 && Text.get( "instance_merge.apps" , { ...say , names: apps.join( ", " ) } ),
			Text.get( "instance_merge.browsers" ),
			Text.get( "instance_merge.final" , say ),
		];
		const start = Build.button( Text.get( "merge.start" ) , async () => {
			const left = await this.start( from.id , into.id );
			Manage.leave( left.length === 0 ? Text.get( "instance_merge.started" ) : Text.get( "instance_merge.some_left" , { names: Sharing.join( left ) } ) );
			Carrying.keepUp( Page.current ).catch( ( error ) => console.error( error ) );
		} , "btn-primary" );
		return [ Text.get( "merge.title" , say ) , Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , Build.buttons( start ) ) ];
	},

	// start puts everything in line, and gives the names of what could not go.
	async start( from , to ) {
		await Owner.open();
		const { groups , people } = await this.what( from );
		// A group that an app is for takes that along.
		const { left_out: left } = await Transport.send( "instances.bring_apps" , { from , to } );
		const attempt = async ( name , work ) => {
			try { await work(); } catch ( error ) {
				if ( ![ "not_possible" , "changed" ].includes( error.code ) ) throw error;
				console.error( error );
				left.push( name );
			}
		};
		for ( const group of groups ) {
			let name = "";
			await attempt( name , async () => {
				const wanted = { group , from , to , members: [] };
				const plan = await Transport.send( "carry.plan" , wanted );
				name = plan.name;
				await Carrying.startGroup( { ...wanted , into: plan.into } , plan );
			});
			if ( left.at( -1 ) === "" ) left[ left.length - 1 ] = name || Text.get( "sharing.somebody" );
		}
		for ( const { account , name , role , is_owner } of people ) await attempt( name , async () => {
			// The owner goes into the account that they have there.
			const wanted = { account , to , role , joins: is_owner };
			const { shared } = await Transport.send( "carry.plan" , wanted );
			// What is under a group went with that. The rest goes along, and can be shared again there.
			wanted.picks = [ ...new Set( shared.filter( ( { group } ) => group === null ).map( ( { list } ) => list ) ) ].map( ( list ) => ( { list , what: "go" } ) );
			await Carrying.start( wanted , await Transport.send( "carry.plan" , wanted ) );
		});
		return left;
	},
};
