// Reads QR and bar codes in a picture, with the reader of the browser.
const Codes = {
	KINDS: [ "qr_code" , "data_matrix" , "aztec" , "pdf417" , "ean_13" , "ean_8" , "upc_a" , "upc_e" , "code_128" , "code_39" , "code_93" , "itf" , "codabar" ],

	// reader gives a function that finds the first code in a picture, as { text , kind }, or null.
	async reader() {
		const has = typeof BarcodeDetector === "undefined" ? [] : await BarcodeDetector.getSupportedFormats().catch( () => [] );
		const formats = this.KINDS.filter( ( kind ) => has.includes( kind ) );
		if ( formats.length === 0 ) throw Capture.missing();
		const detector = new BarcodeDetector( { formats } );
		return async ( picture ) => {
			const [ found ] = await detector.detect( picture );
			return found ? { text: found.rawValue , kind: found.format } : null;
		};
	},
};
