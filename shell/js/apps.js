// The Apps screen.
const AppList = {
	// A host with only one app has just its exports here.
	get HEADING() {
		return Shell.onlyApp ? "moving.heading" : "apps.heading";
	},

	// What the form offers: pages, lambdas and instances.
	offers: null,

	async show() {
		const { items , ...offers } = await Transport.send( "apps.all" );
		if ( Shell.onlyApp ) return [ await Exports.card( items , offers.instances ) ];
		this.offers = offers;
		const rows = items.map( ( app ) => Build.row( {
			icon: "grid" , name: app.name , details: [ "/" + app.slug ] , problem: Build.sentence( app.problem ) , open: () => Manage.enter( () => this.one( app ) ),
		}));
		const add = Build.button( Text.get( "apps.add" ) , () => Manage.enter( () => this.one( null ) ) , "btn-primary" );
		return [ Build.card( "" , Build.rows( rows , Text.get( "home.empty" ) ) , Build.buttons( add ) ) , await AppUsage.unused() , await Exports.card( items , offers.instances ) ];
	},

	async one( app ) {
		const id = app?.id;
		const editor = new Editor( {
			text: app?.text ?? "",
			look: ( input ) => Transport.send( "apps.look" , { id , ...input } ),
			form: ( editor ) => this.form( editor ),
			save: async ( text ) => ( await Transport.send( "apps.save" , { id , text , base: app?.text } ) ).problems,
		});
		const shown = [ app?.name ?? Text.get( "apps.add" ) , await editor.open() ];
		if ( !app ) return shown;
		const back = app.has_before && Build.button( Text.get( "apps.go_back_button" ) , async () => {
			const { problems } = await Transport.send( "apps.go_back" , { id , base: app.text } );
			if ( problems.length > 0 ) throw new HostError( 400 , { code: "" , message: Build.sentence( problems[ 0 ].message ) } );
			Manage.leave( Text.get( "apps.went_back" ) );
		});
		const remove = Devices.button( "devices.remove" , async () => {
			await Transport.send( "apps.remove" , { id } );
			Manage.leave( Text.get( "apps.removed" ) );
		});
		const usage = await AppUsage.ofApp( id , this.offers.instances.filter( ( one ) => app.instances.includes( one.id ) ) );
		return [ ...shown , usage , Build.card( Text.get( "apps.more" ) , Build.line( Text.get( "apps.remove_help" ) , "" ) , Build.buttons( back , remove ) ) ];
	},

	form( editor ) {
		const instances = this.offers.instances.map( ( { short_name , name } ) => [ short_name , name ] );
		return [
			editor.line( Text.get( "apps.name" ) , [ "name" ] ),
			editor.line( Text.get( "apps.slug" ) , [ "slug" ] , Text.get( "apps.slug_help" ) ),
			editor.line( Text.get( "apps.description" ) , [ "description" ] ),
			editor.line( Text.get( "apps.icon" ) , [ "icon" ] , Text.get( "apps.icon_help" ) ),
			editor.line( Text.get( "apps.color" ) , [ "color" ] , Text.get( "apps.color_help" ) ),
			editor.toggle( Text.get( "apps.listed" ) , [ "listed" ] , true ),
			this.pages( editor ),
			editor.some( Text.get( "apps.lambdas" ) , [ "lambdas" ] , this.offers.lambdas.map( ( name ) => [ name , name ] ) ),
			editor.some( Text.get( "apps.instances" ) , [ "instances" ] , instances ),
			editor.line( Text.get( "apps.address" ) , [ "address" ] , Text.get( "apps.address_help" ) ),
		];
	},

	// pages has one row for each address of the app, and a last one for another.
	pages( editor ) {
		const options = this.offers.pages.map( ( name ) => [ name , name ] );
		const pages = Object.entries( editor.value( [ "pages" ] ) ?? {} );
		const redraw = async ( path , value ) => { await editor.set( [ "pages" , path ] , value ); editor.show(); };
		const rows = pages.map( ( [ path , page ] ) => {
			const select = Build.select( options , String( page ) );
			select.setAttribute( "aria-label" , path );
			select.addEventListener( "change" , () => editor.set( [ "pages" , path ] , select.value ) );
			const remove = Build.button( Text.get( "devices.remove" ) , () => redraw( path , null ) );
			remove.setAttribute( "aria-label" , Text.get( "apps.page_remove" , { path } ) );
			return Build.make( "div" , "shell-page" , Build.make( "code" , "" , path ) , select , remove );
		});
		const path = Build.input( pages.length === 0 ? "/" : "" );
		path.placeholder = "/more";
		path.setAttribute( "aria-label" , Text.get( "apps.page_path" ) );
		const page = Build.select( [ [ "" , Text.get( "apps.page_choose" ) ] , ...options ] );
		page.setAttribute( "aria-label" , Text.get( "apps.page" ) );
		const add = Build.button( Text.get( "apps.page_add" ) , async () => { if ( path.value.trim() && page.value ) await redraw( path.value.trim() , page.value ); } );
		return Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( "apps.pages" ) ) , ...rows , Build.make( "div" , "shell-page" , path , page , add ) );
	},
};
