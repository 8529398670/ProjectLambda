// The invites of an instance on the People screen: making one, showing its link once, and what can
// be done with one that is out there.
const Invites = {
	DAYS: [ 1 , 7 , 30 , 90 , 365 ],

	card( invites , place , own ) {
		const rows = ( those ) => Build.rows( those.map( ( one ) => this.row( one , place , own ) ) , Text.get( "invites.none" ) );
		const [ open , old ] = [ true , false ].map( ( isOpen ) => invites.filter( ( { state } ) => ( state === "open" ) === isOpen ) );
		return Build.card( Text.get( "invites.heading" ) , rows( open ) , old.length > 0 && Build.more( Text.get( "invites.old" , { count: old.length } ) , rows( old ) ) );
	},

	nameOf( { name , places } ) {
		return name ?? Text.get( places ? "invites.group" : "invites.one" );
	},

	details( { role , by , places , count , joined , ends_at , state } ) {
		return [
			[ PeopleList.roleName( role ) , by && Text.get( "invites.by" , { name: by } ) ].filter( Boolean ).join( " · " ),
			places && Text.get( "invites.places" , { count , places } ),
			joined.length > 0 && Text.get( "invites.joined" , { names: joined.join( ", " ) } ),
			state === "open" && Text.get( "invites.ends" , { time: Build.time( ends_at ) } ),
		];
	},

	row( invite , place , own ) {
		return Build.row( {
			icon: invite.places ? "people" : "envelope",
			name: this.nameOf( invite ),
			details: [ ...this.details( invite ) , invite.state !== "open" && Text.get( `invites.is_${invite.state}` ) ],
			// A full link of a group still lets those with a PIN back in.
			...invite.may_change && ( [ "open" , "over" ].includes( invite.state ) || invite.state === "full" && invite.places ) && { open: () => Manage.enter( () => this.one( invite , place , own ) ) },
		});
	},

	days( value = "7" ) {
		return Build.select( this.DAYS.map( ( days ) => [ String( days ) , Text.get( days === 1 ? "invites.day" : "invites.days" , { count: days } ) ] ) , value );
	},

	form( place , own ) {
		const [ name , kind , days ] = [ Object.assign( Build.input() , { maxLength: 80 } ) , Build.select( [ [ "one" , Text.get( "invites.one" ) ] , [ "group" , Text.get( "invites.group" ) ] ] , "one" ) , this.days() ];
		const places = Object.assign( Build.input( "10" , "number" ) , { min: 1 , max: 1000 , required: true } );
		const roles = Build.make( "div" );
		let role;
		const [ forOne , forMany ] = [ Build.field( Text.get( "invites.name" ) , name , Text.get( "invites.name_help" ) ) , Build.field( Text.get( "invites.how_many" ) , places ) ];
		const draw = () => {
			const isGroup = kind.value === "group";
			role = PeopleList.roles( place.role , "user" , isGroup ? "user" : "owner" );
			roles.replaceChildren( Build.field( Text.get( "instances.role" ) , role ) );
			forOne.hidden = isGroup;
			// A field that is out of sight does not hold up the form.
			forMany.hidden = places.disabled = !isGroup;
		};
		kind.addEventListener( "change" , draw );
		draw();
		const groups = PeopleList.groups( place.groups );
		const holder = Build.make( "div" );
		holder.append( InstanceList.form( "" , Text.get( "account.device_button" ) , async () => {
			const isGroup = kind.value === "group";
			await Called.sure( null , [ Called.placeOf( place.id ) , ...groups.chosen() ] );
			const more = { days: Number( days.value ) , groups: groups.chosen() , ...isGroup ? { places: Number( places.value ) } : name.value.trim() && { name: name.value } };
			holder.replaceChildren( this.result( await Letting.invite( own.id , role.value , more ) , isGroup ? "invites.link_group" : "invites.link_one" ) );
		} , Build.field( Text.get( "invites.kind" ) , kind ) , forOne , forMany , roles , groups.field( "invites.groups" ) , Build.field( Text.get( "invites.lasts" ) , days ) ) );
		return [ Text.get( "invites.make" ) , holder ];
	},

	// one shows an invite whose link is out there. The link itself is not known any more.
	one( invite , place , own ) {
		const days = this.days();
		// One that was deleted since then is left out.
		const there = place.groups.filter( ( { id } ) => invite.groups?.includes( id ) );
		const holder = Build.make( "div" );
		const again = own && Build.button( Text.get( "invites.again" ) , async () => {
			const { role , places , count , name } = invite;
			const groups = there.map( ( { id } ) => id );
			await Called.sure( null , [ Called.placeOf( place.id ) , ...groups ] );
			const more = { days: Number( days.value ) , instead: invite.id , groups , ...places ? { places: places - count } : name && { name } };
			holder.replaceChildren( this.result( await Letting.invite( own.id , role , more ) , places ? "invites.link_group" : "invites.link_one" ) );
		});
		const cancel = Devices.button( "invites.cancel" , async () => {
			await Transport.send( "invites.cancel" , { id: invite.id } );
			Manage.leave( Text.get( "invites.cancelled" ) );
		});
		if ( invite.state !== "full" ) holder.append( InstanceList.form( "" , Text.get( "invites.set_end" ) , async () => {
			await Transport.send( "invites.extend" , { id: invite.id , days: Number( days.value ) } );
			Manage.leave( Text.get( "editor.saved" ) );
		} , ...this.details( invite ).filter( Boolean ).map( ( text ) => Build.line( text , "" ) ) , Build.make( "div" , "mt-3" , Build.field( Text.get( "invites.from_now" ) , days ) ) ) );
		return [ this.nameOf( invite ) , holder , Build.card( Text.get( "invites.link" ) , Build.line( Text.get( invite.state === "full" ? "invites.full_help" : "invites.again_help" ) , "" ) , again && there.length > 0 && Build.line( Text.get( "invites.again_groups" , { names: Sharing.join( there.map( ( { id , name } ) => Called.say( id , name ) ) ) } ) , "mt-3" ) , Build.buttons( invite.state !== "full" && again , cancel ) ) ];
	},

	// result shows a link once, with every way to pass it on.
	result( { link , expires_at } , help ) {
		const field = Object.assign( Build.input( link ) , { readOnly: true } );
		field.classList.add( "shell-link" );
		field.addEventListener( "focus" , () => field.select() );
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , link , field ) );
		const share = Boolean( navigator.share ) && Build.button( Text.get( "invites.share" ) , () => navigator.share( { url: link } ).catch( ( error ) => {
			// Whoever closes the list of apps changed their mind.
			if ( error.name !== "AbortError" ) throw error;
		}));
		const canvas = Build.make( "canvas" , "shell-qr" );
		canvas.setAttribute( "role" , "img" );
		canvas.setAttribute( "aria-label" , Text.get( "invites.qr" ) );
		Qr.draw( canvas , link );
		return Build.card( "" , Build.line( Text.get( help , { time: Build.time( expires_at ) } ) , "mb-3" ) , Build.field( Text.get( "invites.link" ) , field ) , Build.buttons( copy , share ) , Build.make( "div" , "mt-3" , canvas ) );
	},
};
