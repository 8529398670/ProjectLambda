// Zip files, for exports that anything can open. What is made here is not compressed, and what
// is read can be. Files and the whole can be larger than 4 GB.
const Zip = {
	// How much is read at once, in bytes.
	PART: 4 * 1024 * 1024,
	// From here on a size has its place in the longer form.
	LARGE: 0xffffffff,
	MANY: 0xffff,
	// How far from the end the last record can begin.
	END: 22 + 0xffff,

	table: null,

	bad() {
		return new HostError( 400 , { code: "bad_zip" , message: "This zip file cannot be read." , source: "browser" } );
	},

	// add goes on with a checksum.
	add( sum , bytes ) {
		this.table ??= Uint32Array.from( { length: 256 } , ( _ , byte ) => {
			let value = byte;
			for ( let bit = 0; bit < 8; bit++ ) value = value & 1 ? 0xedb88320 ^ value >>> 1 : value >>> 1;
			return value;
		} );
		for ( const byte of bytes ) sum = this.table[ ( sum ^ byte ) & 0xff ] ^ sum >>> 8;
		return sum;
	},

	async sum( blob ) {
		let sum = -1;
		for ( let at = 0; at < blob.size; at += this.PART ) sum = this.add( sum , await Files.bytesOf( blob.slice( at , at + this.PART ) ) );
		return ( sum ^ -1 ) >>> 0;
	},

	// numbers writes [ size , value ] pairs, the lowest byte first.
	numbers( ...pairs ) {
		const bytes = new Uint8Array( pairs.reduce( ( size , [ one ] ) => size + one , 0 ) );
		let at = 0;
		for ( const [ size , value ] of pairs ) {
			for ( let left = BigInt( value ) , end = at + size; at < end; at++ , left >>= 8n ) bytes[ at ] = Number( left & 0xffn );
		}
		return bytes;
	},

	// make gives a zip file with these files, each with its `path` and a `blob`.
	async make( files ) {
		const now = new Date();
		const time = now.getHours() << 11 | now.getMinutes() << 5 | now.getSeconds() >> 1;
		const date = now.getFullYear() - 1980 << 9 | now.getMonth() + 1 << 5 | now.getDate();
		const [ parts , list ] = [ [] , [] ];
		let at = 0;
		for ( const { path , blob } of files ) {
			const [ name , sum , size ] = [ Crypt.utf8( path ) , await this.sum( blob ) , blob.size ];
			const [ isLarge , isFar ] = [ size >= this.LARGE , at >= this.LARGE ];
			// Both halves say the same: names are UTF-8, nothing is compressed.
			const about = ( ...more ) => [ [ 2 , 45 ] , [ 2 , 0x0800 ] , [ 2 , 0 ] , [ 2 , time ] , [ 2 , date ] , [ 4 , sum ] , ...[ size , size ].map( ( one ) => [ 4 , isLarge ? this.LARGE : one ] ) , [ 2 , name.length ] , ...more ];
			const sizes = isLarge ? [ [ 8 , size ] , [ 8 , size ] ] : [];
			const extra = ( pairs ) => pairs.length > 0 ? this.numbers( [ 2 , 1 ] , [ 2 , pairs.length * 8 ] , ...pairs ) : new Uint8Array();
			const near = extra( sizes );
			const head = this.numbers( [ 4 , 0x04034b50 ] , ...about( [ 2 , near.length ] ) );
			const far = extra( [ ...sizes , ...isFar ? [ [ 8 , at ] ] : [] ] );
			list.push( this.numbers( [ 4 , 0x02014b50 ] , [ 2 , 45 ] , ...about( [ 2 , far.length ] , [ 2 , 0 ] , [ 2 , 0 ] , [ 2 , 0 ] , [ 4 , 0 ] , [ 4 , isFar ? this.LARGE : at ] ) ) , name , far );
			parts.push( head , name , near , blob );
			at += head.length + name.length + near.length + size;
		}
		const [ start , size , count ] = [ at , list.reduce( ( sum , { length } ) => sum + length , 0 ) , files.length ];
		if ( count >= this.MANY || start + size >= this.LARGE ) {
			list.push( this.numbers( [ 4 , 0x06064b50 ] , [ 8 , 44 ] , [ 2 , 45 ] , [ 2 , 45 ] , [ 4 , 0 ] , [ 4 , 0 ] , [ 8 , count ] , [ 8 , count ] , [ 8 , size ] , [ 8 , start ] ) );
			list.push( this.numbers( [ 4 , 0x07064b50 ] , [ 4 , 0 ] , [ 8 , start + size ] , [ 4 , 1 ] ) );
		}
		const short = ( value , most ) => Math.min( value , most );
		list.push( this.numbers( [ 4 , 0x06054b50 ] , [ 2 , 0 ] , [ 2 , 0 ] , [ 2 , short( count , this.MANY ) ] , [ 2 , short( count , this.MANY ) ] , [ 4 , short( size , this.LARGE ) ] , [ 4 , short( start , this.LARGE ) ] , [ 2 , 0 ] ) );
		return new Blob( [ ...parts , ...list ] , { type: "application/zip" } );
	},

	// reader reads numbers one after the other.
	reader( bytes , at = 0 ) {
		return {
			next: ( size ) => {
				if ( at + size > bytes.length ) throw this.bad();
				let value = 0;
				for ( let byte = size - 1; byte >= 0; byte-- ) value = value * 256 + bytes[ at + byte ];
				at += size;
				return value;
			},
			take: ( size ) => {
				if ( at + size > bytes.length ) throw this.bad();
				at += size;
				return bytes.subarray( at - size , at );
			},
			isDone: () => at >= bytes.length,
		};
	},

	// open gives the files of a zip file by their path. Each is read once something wants its
	// `blob()`.
	async open( zip ) {
		const from = Math.max( 0 , zip.size - this.END );
		const tail = await Files.bytesOf( zip.slice( from ) );
		const isAt = ( at , sign ) => at >= 0 && this.reader( tail , at ).next( 4 ) === sign;
		let end = tail.length - 22;
		while ( end >= 0 && !isAt( end , 0x06054b50 ) ) end--;
		if ( end < 0 ) throw this.bad();
		const last = this.reader( tail , end + 10 );
		let [ count , size , start ] = [ last.next( 2 ) , last.next( 4 ) , last.next( 4 ) ];
		if ( isAt( end - 20 , 0x07064b50 ) ) {
			const place = this.reader( tail , end - 12 ).next( 8 );
			const longer = this.reader( await Files.bytesOf( zip.slice( place , place + 56 ) ) );
			if ( longer.next( 4 ) !== 0x06064b50 ) throw this.bad();
			longer.take( 28 );
			[ count , size , start ] = [ longer.next( 8 ) , longer.next( 8 ) , longer.next( 8 ) ];
		}
		if ( start + size > zip.size ) throw this.bad();
		const list = this.reader( await Files.bytesOf( zip.slice( start , start + size ) ) );
		const files = new Map();
		for ( ; count > 0; count-- ) {
			if ( list.next( 4 ) !== 0x02014b50 ) throw this.bad();
			list.take( 4 );
			const [ flags , method ] = [ list.next( 2 ) , list.next( 2 ) ];
			list.take( 4 );
			const [ sum , packed , size , name , extra , comment ] = [ 4 , 4 , 4 , 2 , 2 , 2 ].map( ( one ) => list.next( one ) );
			list.take( 8 );
			const file = { sum , method , packed , size , at: list.next( 4 ) };
			const path = new TextDecoder().decode( list.take( name ) );
			this.lengthen( file , this.reader( list.take( extra ) ) );
			list.take( comment );
			if ( flags & 1 || method !== 0 && method !== 8 ) throw this.bad();
			if ( !path.endsWith( "/" ) ) files.set( path , { path , size: file.size , blob: () => this.read( zip , file ) } );
		}
		return files;
	},

	// lengthen takes what did not fit from the longer form.
	lengthen( file , extra ) {
		while ( !extra.isDone() ) {
			const [ kind , size ] = [ extra.next( 2 ) , extra.next( 2 ) ];
			const inside = this.reader( extra.take( size ) );
			if ( kind !== 1 ) continue;
			for ( const name of [ "size" , "packed" , "at" ] ) if ( file[ name ] === this.LARGE ) file[ name ] = inside.next( 8 );
		}
	},

	async read( zip , { sum , method , packed , size , at } ) {
		const head = this.reader( await Files.bytesOf( zip.slice( at , at + 30 ) ) );
		if ( head.next( 4 ) !== 0x04034b50 ) throw this.bad();
		head.take( 22 );
		const start = at + 30 + head.next( 2 ) + head.next( 2 );
		let blob = zip.slice( start , start + packed );
		if ( method === 8 ) {
			try { blob = await new Response( blob.stream().pipeThrough( new DecompressionStream( "deflate-raw" ) ) ).blob(); } catch { throw this.bad(); }
		}
		if ( blob.size !== size || await this.sum( blob ) !== sum ) throw this.bad();
		return blob;
	},
};
