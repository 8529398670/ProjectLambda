// The page of one person, for whoever manages the instance. It has numbers and names, and nothing
// of what is in their docs.
const Person = {
	async show( account ) {
		const one = await Transport.send( "everyone.look" , { account } );
		if ( one.id !== account ) throw Firsts.bad( "The host gave another person than the one that was opened." );
		await Called.hear( one.instance.id , [ one ] );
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
			one.may_change && this.rename( one ),
			this.apps( one.apps ),
			!one.is_owner && Why.card( one ),
			this.runs( one ),
			this.storage( one.use , one.role === "owner" ),
			mayLimit && Limits.card( Text.get( "limits.heading" ) , one.use , async ( limits ) => {
				await Transport.send( "members.set_limits" , { account , limits } );
				Manage.leave( Text.get( "editor.saved" ) );
			}),
			this.devices( one ),
			this.pick( one ),
			...one.places.map( ( place ) => this.place( place ) ),
			isOwner && !one.is_owner && await this.add( one ),
			isOwner && await Carry.of( one ),
			isOwner && one.is_owner && await Merge.of( one ),
			isOwner && !one.is_owner && await Union.of( one ),
			one.may_change && await Copies.card( one ),
			one.may_change && await Copies.duplicate( one ),
			isOwner && !one.is_owner && Copies.mirrors( one ),
			isOwner && await Exports.person( [ { id: one.id , name: one.name } ] ),
			one.may_help && Second.ofMember( one ),
			one.may_help && this.help( one , isOwner ),
			one.may_change && this.remove( one ),
		];
	},

	// known gives what this browser can find out about the accounts that the host says are theirs, by the
	// keys that the person signed. It is null if this person has no account of their own there to ask with.
	async known( { id , instance , places } ) {
		const { items } = await Transport.send( "accounts.list" );
		const own = items.find( ( one ) => one.instance.id === instance.id && !one.is_over );
		if ( !own ) return null;
		const { me , ask } = await Sharing.open( await Page.openAccount( own.id ) );
		const ids = [ ...new Set( [ id , ...places.map( ( { account } ) => account ) ] ) ];
		// This tab can know them from before a merge, or from before one was taken apart.
		return Trust.anew( me , ask , ids );
	},

	// restore makes the link that opens somebody's docs. Whose they are is not for the host to say.
	async restore( one ) {
		await Called.sure( null , [ one.id ] );
		const known = await this.known( one );
		const { state , person , newest } = known?.get( one.id ) ?? {};
		if ( known && ( state === "changed" || newest === 0 || person !== one.person ) ) throw Firsts.bad( "The keys of this account are not those of the person whom the host names." );
		if ( !known && !await Ask.show( Text.get( "person.restore" ) , Text.get( "person.restore_unchecked" , { name: one.name } ) , Text.get( "person.restore" ) , Text.get( "ask.no" ) ) ) throw Sharing.saidNo();
		return Letting.restore( one.person );
	},

	// removed remembers who was removed. Of the other accounts of the person, only those count that have
	// their keys, or the host could have somebody else taken off every list.
	async removed( one , isEverywhere ) {
		const theirs = [ one.id ];
		if ( isEverywhere ) try {
			const known = await this.known( one );
			const own = known?.get( one.id );
			for ( const [ id , { person , newest , state } ] of known ?? [] ) if ( id !== one.id && own.newest > 0 && newest > 0 && state !== "changed" && person === own.person ) theirs.push( id );
		} catch ( error ) {
			console.error( error );
		}
		return theirs;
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
			one.groups.length > 0 && Text.get( "person.groups" , { names: one.groups.map( ( { name } ) => name ).join( ", " ) } ),
		];
		return Build.card( "" , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "" ) ) );
	},

	// place is what they are in another instance, for the owner.
	place( { account , instance , role , is_guest , groups , ends , is_over , apps , use } ) {
		const lines = [
			PeopleList.roleName( role ),
			is_guest && Text.get( "linked.guest" ),
			groups.length > 0 && Text.get( "person.groups" , { names: groups.map( ( { name } ) => name ).join( ", " ) } ),
			PeopleList.ending( { ends , is_over } ),
			Text.get( "person.used" , { used: Build.bytes( use.used ) } ),
			Text.get( "person.can_open" , { names: apps.filter( ( { may_open } ) => may_open ).map( ( { name } ) => name ).join( ", " ) || "–" } ),
		];
		return Build.card( instance?.name ?? "" , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "" ) ) , Build.buttons( Build.button( Text.get( "attention.open" ) , () => Manage.enter( () => this.show( account ) ) ) ) );
	},

	rename( { id , name } ) {
		const field = Build.input( name );
		field.maxLength = 100;
		return InstanceList.form( Text.get( "person.name" ) , Text.get( "editor.save" ) , async () => {
			if ( field.value.trim() === "" ) return field.focus();
			await Called.sure( null , [ id ] );
			await Transport.send( "everyone.rename" , { account: id , name: field.value } );
			Manage.leave( Text.get( "editor.saved" ) );
		} , Build.field( Text.get( "person.name" ) , field , Text.get( "person.name_help" ) ) );
	},

	// runs has the keys for scripts, and what runs without them.
	runs( { keys , schedules , always = [] } ) {
		if ( keys.length + schedules.length + always.length === 0 ) return null;
		const ofKeys = keys.map( ( { name , used_at } ) => Build.row( { icon: "key" , name , details: [ used_at ? Text.get( "devices.used" , { time: Build.time( used_at ) } ) : Text.get( "person.never_used" ) ] } ) );
		const others = schedules.map( ( { name , is_trigger , is_paused , ran_at } ) => Build.row( { icon: is_trigger ? "lightning" : "clock" , name , details: [ Text.get( is_paused ? "person.paused" : is_trigger ? "person.trigger" : "person.schedule" ) , ran_at && Text.get( "person.ran" , { time: Build.time( ran_at ) } ) ] } ) );
		const stay = always.map( ( { name , since } ) => Build.row( { icon: "power" , name , details: [ Text.get( "person.always" , { time: Build.time( since ) } ) ] } ) );
		return Build.card( Text.get( "person.runs" ) , Build.rows( [ ...ofKeys , ...others , ...stay ] , "" ) );
	},

	// pick says what the owner's overall pick means for them.
	pick( { pick } ) {
		if ( !pick ) return null;
		const lines = [ Text.get( `person.host_${pick.host_access}` ) , Text.get( `person.keys_${pick.key_access}` ) , Text.get( `person.back_${pick.owner_recovery}` ) , Text.get( pick.is_own ? "person.pick_own" : "person.pick_usual" ) ];
		return Build.card( Text.get( "person.pick" ) , ...lines.map( ( text ) => Build.line( text , "" ) ) );
	},

	// add puts them into one more instance, without an invite.
	async add( one ) {
		const { items } = await Transport.send( "members.places" );
		const there = new Set( [ one.instance.id , ...one.places.map( ( { instance } ) => instance?.id ) ] );
		const others = items.filter( ( { id } ) => !there.has( id ) );
		if ( others.length === 0 ) return null;
		const instance = Build.select( others.map( ( { id , name } ) => [ id , name ] ) , others[ 0 ].id );
		const role = PeopleList.roles( "owner" , "user" );
		const groups = Build.make( "div" , "" );
		let chosen = () => [];
		const draw = async () => {
			const { id } = others.find( ( { id } ) => id === instance.value );
			const { groups: all } = await Transport.send( "app_rights.list" , { instance: id } );
			await Called.hear( id , all );
			if ( id !== instance.value ) return;
			const made = PeopleList.groups( all );
			chosen = made.chosen;
			groups.replaceChildren( ...[ made.field( "person.add_groups" ) ].filter( Boolean ) );
		};
		instance.addEventListener( "change" , () => { draw().catch( ( error ) => Manage.tell( Screen.sayingOf( error ) ) ); } );
		await draw();
		return InstanceList.form( Text.get( "person.add_heading" ) , Text.get( "person.add" ) , async () => {
			await Called.sure( null , [ one.id ] );
			const [ into , wanted ] = [ instance.value , chosen() ];
			const { id: account } = await Transport.send( "everyone.add" , { account: one.id , instance: into , role: role.value } );
			for ( const group of wanted ) await Everyone.sign( { into: group } , [ { instance: into , account } ] );
			Manage.leave( Text.get( "person.added" ) );
		} , Build.line( Text.get( "person.add_help" ) , "mb-3" ) , Build.field( Text.get( "instances.one" ) , instance ) , Build.field( Text.get( "instances.role" ) , role ) , groups );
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
	help( one , isOwner ) {
		const { id } = one;
		const place = Build.make( "div" , "mt-3" );
		const show = ( made , help ) => place.replaceChildren( Invites.result( made , help ) );
		const sign = Build.button( Text.get( "person.make_link" ) , async () => {
			await Called.sure( null , [ id ] );
			const made = await Transport.send( "members.make_link" , { account: id } );
			show( { ...made , link: SignIn.write( location.origin , made.link ) } , "person.link_help" );
		});
		const restore = isOwner && Build.button( Text.get( "person.restore" ) , async () => show( await this.restore( one ) , "person.restore_help" ) );
		return Build.card( Text.get( "person.help" ),
			Build.line( Text.get( "person.help_link" ) , "" ),
			isOwner && Build.line( Text.get( "person.help_restore" ) , "mt-2" ),
			Build.buttons( sign , restore ),
			place,
		);
	},

	remove( one ) {
		const { id , instance , places } = one;
		const button = ( text , more ) => Devices.button( text , async () => {
			await Called.sure( null , [ id ] );
			// The host has nothing of them any more after that.
			const gone = await this.removed( one , Boolean( more ) );
			const { left } = await Transport.send( "members.remove" , { account: id , ...more } );
			await Firsts.remove( gone );
			Manage.leave( Text.get( left > 0 ? "person.removed_left" : "person.removed" , { count: left } ) );
		});
		return Build.card( Text.get( "instances.remove_heading" ) , Build.line( Text.get( "person.remove_help" , { instance: instance.name } ) , "" ),
			Build.buttons( button( "person.remove_here" ) , places.length > 0 && button( "person.remove_everywhere" , { everywhere: true } ) ) );
	},
};
