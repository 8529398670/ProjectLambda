// One known answer for each thing that crypto.js does. The shell tries them at every
// start. They are lines of tests/vectors.json, and a browser test compares the two.
const KNOWN_ANSWERS = {
	subkey: {
		label: "lambda.sign",
		parent: "759ef23a1c151bccfbac47a18f8015932f0258bf30085575ae907155a0cab6d6",
		of: "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf",
		key: "0c09977ecbc8564f5ea56a9cfcc35185840c1d6d024cf6fc740a79f799779569",
	},
	sealed: {
		label: "doc.body",
		key: "404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f",
		fields: [ "20212223-2425-2627-2829-2a2b2c2d2e2f" , 1 ],
		nonce: "808182838485868788898a8b8c8d8e8f9091929394959697",
		value: "{\"title\":\"Milk\"}",
		sealed: "01808182838485868788898a8b8c8d8e8f909192939495969779810290b45e3c5610aeb170ea04e12846977e6dbbe1525287e59969b4fe64ed",
	},
	box: {
		label: "owner.key",
		secret: "d476512cffd1e3b21dc70b59499116ce07cff751f72a8c94e9063b774a1e6433",
		fingerprint: "4fb5570444e60c81c310985226c4d6dd",
		fields: [ 3 , "70717273-7475-7677-7879-7a7b7c7d7e7f" ],
		randomness: "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f40",
		nonce: "808182838485868788898a8b8c8d8e8f9091929394959697",
		value: "Ünlocked 🔑 value",
		hash: "f392c218c40bc5f7ca3a643b20d5d045f0511ba9fbac39d99ac893229e0db77a",
	},
	signature: {
		label: "collection.mode",
		secret: "84b461f02d610e4f54f4b13275b4ee9b3783c63315c8fc36a89d5ab903498214",
		public: "b794925b3c000cecb9efdbdb0659033e2ec21dc93779163cf9ded90cb7894e16",
		fields: [ "10111213-1415-1617-1819-1a1b1c1d1e1f" , "60616263-6465-6667-6869-6a6b6c6d6e6f" , 1 , 2 ],
		signature: "81d650b2d54564963c58451a177a780fd30edda7cb068e73b35d10e7102e8d0c5d38d78cb2a4891f5a58266a52e4ecfc58a921365796a919cd7d9e32f86745a706",
	},
};
