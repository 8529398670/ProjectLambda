// The page of one person, for whoever manages the instance. It has numbers and names, and nothing
// of what is in their docs.
const Person = {
	async show( account ) {
		const one = await Transport.send( "members.look" , { account } );
		const isOwner = one.own_role === "owner";
		const mayLimit = one.role !== "owner" && ( one.may_change && PeopleList.isAtLeast( one.own_role , "instance-admin" ) || isOwner && one.is_self );
		if ( one.is_service ) return [
			one.name,
			this.about( one ),
			one.may_change && await ApiKeys.card( account ),
			one.may_change && this.role( one ),
			one.may_change && this.end( one ),
			this.apps( one.apps ),
			this.storage( one.use , false ),
			one.may_change && this.remove( one ),
		];
		return [
			one.name,
			this.about( one ),
			one.may_change && this.role( one ),
			one.may_change && this.end( one ),
			this.apps( one.apps ),
			this.storage( one.use , one.role === "owner" ),
			mayLimit && Limits.card( Text.get( "limits.heading" ) , one.use , async ( limits ) => {
				await Transport.send( "members.set_limits" , { account , limits } );
				Manage.leave( Text.get( "editor.saved" ) );
			}),
			this.devices( one ),
			one.may_help && Second.ofMember( one ),
			one.may_help && this.help( one , isOwner ),
			one.may_change && this.remove( one ),
		];
	},

	about( one ) {
		const lines = [
			`${PeopleList.roleName( one.role )} · ${one.instance.name}`,
			one.is_service && Text.get( "robots.body" ),
			one.is_owner && one.role !== "owner" && Text.get( "people.of_owner" ),
			one.invited_by && Text.get( "person.invited_by" , { name: one.invited_by } ),
			one.joined_at && Text.get( "person.joined" , { time: Build.time( one.joined_at ) } ),
			one.used_at && Text.get( "people.used" , { time: Build.time( one.used_at ) } ),
			PeopleList.ending( one ),
		];
		const places = one.places.filter( ( { account } ) => account !== one.id );
		return Build.card( "" , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "" ) ),
			places.length > 0 && Build.make( "div" , "mt-3" , Build.rows( places.map( ( { account , instance , role } ) => Build.row( { icon: "buildings" , name: instance , details: [ PeopleList.roleName( role ) ] , open: () => Manage.enter( () => this.show( account ) ) } ) ) , "" ) ) );
	},

	role( { id , role , own_role } ) {
		const select = PeopleList.roles( own_role , role );
		return InstanceList.form( Text.get( "instances.role" ) , Text.get( "editor.save" ) , async () => {
			await Transport.send( "members.set_role" , { account: id , role: select.value } );
			Manage.leave( Text.get( "editor.saved" ) );
		} , Build.field( Text.get( "instances.role" ) , select ) );
	},

	end( { id , ends } ) {
		const day = Build.input( ends ?? "" , "date" );
		const card = InstanceList.form( Text.get( "person.end_heading" ) , Text.get( "editor.save" ) , async () => {
			if ( day.validity.badInput ) return day.focus();
			await Transport.send( "members.set_end" , { account: id , ends: day.value } );
			Manage.leave( Text.get( "editor.saved" ) );
		} , Build.field( Text.get( "person.end" ) , day , Text.get( "person.end_help" ) ) );
		// Safari does not send a form with a date that was emptied by anything but the keyboard, so
		// only a date that is half written is held back here.
		card.querySelector( "form" ).noValidate = true;
		return card;
	},

	apps( apps ) {
		const rows = apps.map( ( { name , opened_at , may_open } ) => Build.row( {
			icon: "app",
			name,
			details: [ opened_at ? Text.get( "person.opened" , { time: Build.time( opened_at ) } ) : Text.get( "person.never_opened" ) ],
			problem: !may_open && Text.get( "person.cannot_open" ),
		}));
		return Build.card( Text.get( "apps.heading" ) , Build.rows( rows , Text.get( "home.empty" ) ) );
	},

	storage( use , hasNoLimit ) {
		const KINDS = [ "docs" , "files" , "trash" , "copies" , "jobs" ];
		const most = use.limits.storage ?? use.usual.storage;
		const largest = Math.max( 1 , ...KINDS.map( ( kind ) => use[ kind ] ) );
		const said = hasNoLimit ? Text.get( "person.used" , { used: Build.bytes( use.used ) } ) : Text.get( "person.used_of" , { used: Build.bytes( use.used ) , most: Build.bytes( most ) } );
		return Build.card( Text.get( "person.storage" ) , Build.line( said , "mb-3" ) , ...KINDS.filter( ( kind ) => use[ kind ] > 0 ).map( ( kind ) => Usage.part( Text.get( `person.${kind}` ) , use[ kind ] , largest ) ) );
	},

	devices( { id: account , devices , may_help } ) {
		const rows = devices.map( ( { id , name , used_at } ) => {
			const row = Build.row( { icon: /iPhone|iPad|Android/.test( name ) ? "phone" : "laptop" , name: name || Text.get( "device.unknown" ) , details: [ Text.get( "devices.used" , { time: Build.time( used_at ) } ) ] , buttons: [ may_help && Devices.button( "person.sign_out" , async () => {
				await Transport.send( "members.end_device" , { account , id } );
				row.remove();
				Manage.tell( Text.get( "person.signed_out" ) );
			})]});
			return row;
		});
		return Build.card( Text.get( "person.devices" ) , Build.rows( rows , Text.get( "person.no_devices" ) ) );
	},

	// help makes links for somebody who cannot get in. Only the owner can bring the docs back too.
	help( { id , person } , isOwner ) {
		const place = Build.make( "div" , "mt-3" );
		const show = ( made , help ) => place.replaceChildren( Invites.result( made , help ) );
		const sign = Build.button( Text.get( "person.make_link" ) , async () => {
			const made = await Transport.send( "members.make_link" , { account: id } );
			show( { ...made , link: SignIn.write( location.origin , made.link ) } , "person.link_help" );
		});
		const restore = isOwner && Build.button( Text.get( "person.restore" ) , async () => show( await Letting.restore( person ) , "person.restore_help" ) );
		return Build.card( Text.get( "person.help" ),
			Build.line( Text.get( "person.help_link" ) , "" ),
			isOwner && Build.line( Text.get( "person.help_restore" ) , "mt-2" ),
			Build.buttons( sign , restore ),
			place,
		);
	},

	remove( { id , instance , places } ) {
		const button = ( text , more ) => Devices.button( text , async () => {
			const { left } = await Transport.send( "members.remove" , { account: id , ...more } );
			Manage.leave( Text.get( left > 0 ? "person.removed_left" : "person.removed" , { count: left } ) );
		});
		return Build.card( Text.get( "instances.remove_heading" ) , Build.line( Text.get( "person.remove_help" , { instance: instance.name } ) , "" ),
			Build.buttons( button( "person.remove_here" ) , places.length > 1 && button( "person.remove_everywhere" , { everywhere: true } ) ) );
	},
};
