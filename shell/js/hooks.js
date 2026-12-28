// Webhooks of an instance: addresses of other services that hear when a job has ended.
const Webhooks = {
	async card( place ) {
		const { items } = await Transport.send( "webhooks.list" , { instance: place.id } );
		const rows = items.map( ( one ) => this.row( one , place ) );
		const add = Build.button( Text.get( "webhooks.add" ) , () => Manage.enter( () => this.form( place ) ) );
		return Build.card( Text.get( "webhooks.heading" ) , Build.line( Text.get( "webhooks.body" ) , "mb-3" ) , Build.rows( rows , Text.get( "webhooks.none" ) ) , Build.buttons( add ) );
	},

	row( one , place ) {
		const about = { instance: place.id , name: one.name };
		const again = async () => row.closest( ".card" ).replaceWith( await this.card( place ) );
		const row = Build.row( {
			icon: "send",
			name: one.name,
			details: [ one.address , one.at && !one.wrong && Text.get( "webhooks.sent" , { time: Build.time( one.at ) } ) ],
			problem: one.wrong && Text.get( "webhooks.failed" , { time: Build.time( one.at ) , reason: one.wrong } ),
			buttons: [
				Build.button( Text.get( "webhooks.test" ) , async () => {
					const { wrong } = await Transport.send( "webhooks.test" , about );
					await again();
					Manage.tell( wrong ? "" : Text.get( "webhooks.arrived" ) );
				} , Schedules.SMALL ),
				Build.button( Text.get( "webhooks.change" ) , () => Manage.enter( () => this.form( place , one ) ) , Schedules.SMALL ),
				Devices.button( "webhooks.remove" , async () => {
					await Transport.send( "webhooks.remove" , about );
					await again();
				}),
			],
		});
		return row;
	},

	form( place , one ) {
		const name = Object.assign( InstanceList.name( one?.name ?? "" ) , { pattern: "[a-z0-9_\\-]+" , readOnly: one !== undefined } );
		const address = Object.assign( Build.input( one?.address ?? "https://" , "url" ) , { required: true } );
		let isNew = false;
		const holder = Build.make( "div" );
		holder.append( InstanceList.form( "" , Text.get( "editor.save" ) , async () => {
			const { secret } = await Transport.send( "webhooks.save" , { instance: place.id , name: name.value , address: address.value.trim() , ...isNew && { new_secret: true } } );
			if ( secret ) holder.replaceChildren( this.secret( secret ) ); else Manage.leave( Text.get( "editor.saved" ) );
		},
			Build.field( Text.get( "webhooks.name" ) , name , Text.get( "webhooks.name_help" ) ),
			Build.field( Text.get( "webhooks.address" ) , address , Text.get( "webhooks.address_help" ) ),
			one && Build.check( Text.get( "webhooks.new_secret" ) , false , ( isOn ) => { isNew = isOn; } ),
		));
		return [ Text.get( one ? "webhooks.change" : "webhooks.add" ) , holder ];
	},

	// secret shows one the only time that it can be seen.
	secret( secret ) {
		const field = Object.assign( Build.input( secret ) , { readOnly: true } );
		field.classList.add( "shell-link" );
		field.addEventListener( "focus" , () => field.select() );
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , secret , field ) , "btn-primary" );
		return Build.card( "" , Build.field( Text.get( "webhooks.secret" ) , field , Text.get( "webhooks.secret_help" ) ) , Build.buttons( copy ) );
	},
};
