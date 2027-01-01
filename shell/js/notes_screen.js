// The Announcements screen. The owner has those for everybody and the maintenance, and an admin of
// an instance has those of that one.
const NoteList = {
	HEADING: "notes.heading",
	LONGEST: 500,

	async show() {
		const { items , maintenance } = await Transport.send( "notes.list" );
		return [ this.card( items ) , this.maintenance( maintenance ) ];
	},

	// of shows those of one instance.
	async of( { id , name } ) {
		const { items } = await Transport.send( "notes.list" , { instance: id } );
		return [ Text.get( "notes.of" , { instance: name } ) , this.card( items , id ) ];
	},

	card( items , instance ) {
		const rows = items.map( ( one ) => this.row( one , instance ) );
		const add = Build.button( Text.get( "notes.add" ) , () => Manage.enter( () => this.form( instance ) ) , "btn-primary" );
		return Build.card( "" , Build.line( Text.get( instance ? "notes.body_instance" : "notes.body" ) , "mb-3" ) , Build.rows( rows , Text.get( "notes.none" ) ) , Build.buttons( add ) );
	},

	row( one , instance ) {
		const remove = Devices.button( "webhooks.remove" , async () => {
			await Transport.send( "notes.remove" , { id: one.id , ...instance && { instance } } );
			row.remove();
			await Bell.ask();
		});
		const when = one.ends ? Text.get( "notes.between" , { starts: Build.time( one.starts ) , ends: Build.time( one.ends ) } ) : Text.get( "notes.since" , { starts: Build.time( one.starts ) } );
		const row = Build.row( {
			icon: "megaphone",
			name: one.text,
			details: [ when , Text.get( one.is_shown ? "notes.is_shown" : "notes.is_not_shown" ) , one.only && Text.get( "notes.only_some" , { count: one.only.length } ) ],
			buttons: [ Build.button( Text.get( "webhooks.change" ) , () => Manage.enter( () => this.form( instance , one ) ) ) , remove ],
		});
		return row;
	},

	time( value ) {
		const field = document.createElement( "host-date" );
		field.setAttribute( "kind" , "datetime" );
		if ( value ) field.setAttribute( "value" , value );
		return field;
	},

	async form( instance , one ) {
		const text = Object.assign( Build.area( one?.text ?? "" , 3 ) , { required: true , maxLength: this.LONGEST , spellcheck: true } );
		text.classList.remove( "shell-code" );
		const [ starts , ends ] = [ this.time( one?.starts ) , this.time( one?.ends ) ];
		let tells = one?.tells ?? false;
		const places = instance ? [] : ( await Transport.send( "members.places" ) ).items;
		const only = PeopleList.groups( places.length > 1 ? places : [] , one?.only ?? [] );
		// The same one is saved again if the answer got lost.
		const id = one?.id ?? Transport.newId();
		return [ Text.get( one ? "webhooks.change" : "notes.add" ) , InstanceList.form( "" , Text.get( "editor.save" ) , async () => {
			const chosen = only.chosen();
			await Transport.send( "notes.save" , { id , text: text.value , starts: starts.value , ends: ends.value , tells , ...instance && { instance } , ...chosen.length > 0 && { only: chosen } } );
			await Bell.ask();
			Manage.leave( Text.get( "editor.saved" ) );
		},
			Build.field( Text.get( "notes.text" ) , text , Text.get( "notes.text_help" ) ),
			Build.field( Text.get( "notes.starts" ) , starts , Text.get( "notes.starts_help" ) ),
			Build.field( Text.get( "notes.ends" ) , ends , Text.get( "notes.ends_help" ) ),
			only.field( "notes.only" ),
			Build.check( Text.get( "notes.tells" ) , tells , ( isOn ) => { tells = isOn; } ),
		)];
	},

	// maintenance is the card to plan it, and to end it or make it longer.
	maintenance( found ) {
		const mode = Build.select( [ [ "read_only" , Text.get( "maintenance.read_only" ) ] , [ "closed" , Text.get( "maintenance.closed" ) ] ] , found?.mode ?? "read_only" );
		const [ starts , ends ] = [ this.time( found?.starts ) , this.time( found?.ends ) ];
		const again = async ( text ) => {
			await Bell.ask();
			Manage.said = Text.get( text );
			await Shell.open();
		};
		const card = InstanceList.form( Text.get( "maintenance.heading" ) , Text.get( found ? "editor.save" : "maintenance.plan" ) , async () => {
			await Transport.send( "maintenance.plan" , { mode: mode.value , starts: starts.value , ends: ends.value } );
			await again( "editor.saved" );
		},
			Build.line( Text.get( "maintenance.body" ) , "mb-3" ),
			found && Build.line( NotesBar.textOf( { ...found , stage: Date.parse( found.starts ) <= Date.now() ? "on" : "planned" , passes: true } ) , "mb-3" ),
			Build.field( Text.get( "maintenance.mode" ) , mode , Text.get( "maintenance.mode_help" ) ),
			Build.field( Text.get( "maintenance.starts" ) , starts , Text.get( "maintenance.starts_help" ) ),
			Build.field( Text.get( "maintenance.ends" ) , ends , Text.get( "maintenance.ends_help" ) ),
		);
		if ( found ) card.querySelector( ".shell-buttons" ).append( Devices.button( "maintenance.end" , async () => {
			await Transport.send( "maintenance.end" );
			await again( "maintenance.ended" );
		}));
		return card;
	},
};
