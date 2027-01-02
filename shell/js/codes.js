// Reads QR and bar codes in a picture, with the reader of the browser or with the one in `vendor/`.
const Codes = {
	KINDS: [ "qr_code" , "data_matrix" , "aztec" , "pdf417" , "ean_13" , "ean_8" , "upc_a" , "upc_e" , "code_128" , "code_39" , "code_93" , "itf" , "codabar" ],
	// The same kinds by the names of our own reader.
	NAMES: {
		QRCode: "qr_code" , DataMatrix: "data_matrix" , Aztec: "aztec" , PDF417: "pdf417" , EAN13: "ean_13" , EAN8: "ean_8",
		UPCA: "upc_a" , UPCE: "upc_e" , Code128: "code_128" , Code39: "code_39" , Code93: "code_93" , ITF: "itf" , Codabar: "codabar",
	},
	// The version of the shell, as in the addresses of all of its files.
	VERSION: new URL( document.currentScript.src ).search,
	// Our own reader, once a browser needed it.
	own: null,

	// reader gives a function that finds the first code in a picture, as { text , kind }, or null.
	async reader() {
		const has = typeof BarcodeDetector === "undefined" ? [] : await BarcodeDetector.getSupportedFormats().catch( () => [] );
		const formats = this.KINDS.filter( ( kind ) => has.includes( kind ) );
		if ( formats.length === 0 ) return this.ownReader();
		const detector = new BarcodeDetector( { formats } );
		return async ( picture ) => {
			const [ found ] = await detector.detect( picture );
			return found ? { text: found.rawValue , kind: found.format } : null;
		};
	},

	async ownReader() {
		this.own ??= this.load();
		try { await this.own; } catch {
			// The next press tries again. The library does so by itself after a 503, and then without a press.
			this.own = null;
			throw Docs.failure( 502 , "no_reader" , "The reader for codes could not be loaded." );
		}
		const canvas = document.createElement( "canvas" );
		const context = canvas.getContext( "2d" , { willReadFrequently: true } );
		const options = { formats: Object.keys( this.NAMES ) , maxNumberOfSymbols: 1 };
		return async ( video ) => {
			const [ width , height ] = [ video.videoWidth , video.videoHeight ];
			if ( canvas.width !== width || canvas.height !== height ) Object.assign( canvas , { width , height } );
			context.drawImage( video , 0 , 0 );
			const [ found ] = await ZXingWASM.readBarcodes( context.getImageData( 0 , 0 , width , height ) , options );
			return found ? { text: found.text , kind: this.NAMES[ found.format ] } : null;
		};
	},

	// load gets the reader from the host. It is a megabyte, so no browser gets it before it needs it.
	async load() {
		const script = document.createElement( "script" );
		script.src = `/_host/shell/vendor/zxing_reader.js${this.VERSION}`;
		await new Promise( ( resolve , reject ) => {
			Object.assign( script , { onload: resolve , onerror: reject } );
			document.head.append( script );
		}).finally( () => script.remove() );
		const locateFile = ( name ) => `/_host/shell/vendor/${name}${this.VERSION}`;
		await ZXingWASM.prepareZXingModule( { overrides: { locateFile } , fireImmediately: true } );
	},
};
