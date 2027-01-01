// Moving a group to another instance, for the owner: who of its members goes where, what would
// happen, and the start of it.
const CarryGroup = {
	PLACES: [ "both" , "move" , "leave" ],

	// of is the card on the page of an instance. There is none without a group or another instance.
	async of( one ) {
		const [ { items: groups } , { items: places } ] = await Promise.all( [ Transport.send( "carry.groups" , { instance: one.id } ) , Transport.send( "members.places" ) ] );
		const others = places.filter( ( { id } ) => id !== one.id );
		if ( groups.length === 0 || others.length === 0 ) return null;
		const group = Build.select( groups.map( ( { id , name } ) => [ id , name ] ) , groups[ 0 ].id );
		const to = Build.select( others.map( ( { id , name } ) => [ id , name ] ) , others[ 0 ].id );
		return InstanceList.form( Text.get( "carry.group_heading" ) , Text.get( "carry.look" ) , async () => {
			await Called.sure( null , [ group.value ] );
			const wanted = { group: group.value , from: one.id , to: to.value , members: [] };
			await Manage.enter( () => this.preview( wanted , others.find( ( { id } ) => id === wanted.to ) ) );
		} , Build.line( Text.get( "carry.group_help" ) , "mb-3" ) , Build.field( Text.get( "carry.group" ) , group ) , Build.field( Text.get( "instances.one" ) , to ) );
	},

	// preview shows it with what was picked for each member, and again after another pick.
	async preview( wanted , place ) {
		const body = Build.make( "div" );
		let plan;
		const show = async () => {
			plan = await Transport.send( "carry.plan" , wanted );
			// Another look at it is of the same move.
			wanted.into = plan.into;
			body.replaceChildren( this.members( plan , wanted , show ) , this.card( plan , wanted ) );
		};
		await show();
		return [ Text.get( "carry.title" , { name: plan.name , instance: place.name } ) , body ];
	},

	members( plan , wanted , show ) {
		const fields = plan.members.map( ( { account , name , place } ) => {
			const pick = Build.select( this.PLACES.map( ( one ) => [ one , Text.get( `carry.place_${one}` ) ] ) , place );
			pick.addEventListener( "change" , () => {
				wanted.members = [ ...wanted.members.filter( ( one ) => one.account !== account ) , { account , place: pick.value } ];
				Screen.busy( pick , show );
			});
			return Build.field( name , pick );
		});
		return Build.card( Text.get( "carry.members" ) , ...fields );
	},

	card( plan , wanted ) {
		const sealed = plan.docs.reduce( ( all , { browser } ) => all + browser , 0 );
		const lines = [
			Text.get( "carry.group_new" ),
			plan.missing.length > 0 && Text.get( "carry.missing" , { names: plan.missing.join( ", " ) } ),
			plan.apps.length > 0 && Text.get( "carry.apps" , { names: plan.apps.join( ", " ) } ),
			plan.shared > 0 && Text.get( "carry.shared" ),
			Text.get( sealed > 0 ? "carry.group_browser" : "carry.group_signs" , { count: sealed } ),
			Text.get( "carry.meanwhile" ),
		];
		const rows = plan.docs.map( ( { collection , host , browser } ) => Build.row( { icon: "collection" , name: collection , details: [ Text.get( "carry.docs" , { count: host + browser } ) ] } ) );
		const start = Build.button( Text.get( "carry.group_start" ) , async () => {
			await Owner.open();
			await Carry.begin( () => Carrying.startGroup( wanted , plan ) );
			Manage.leave( Text.get( "carry.started" ) );
			// If the owner manages the group, this browser can do the rest.
			Carrying.keepUp( Page.current ).catch( ( error ) => console.error( error ) );
		} , "btn-primary" );
		return Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , Build.rows( rows , Text.get( "carry.group_no_docs" ) ) , Build.buttons( start ) );
	},
};
