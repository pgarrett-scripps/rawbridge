"""Writes blosc.mzMLb and blosc_fletcher32.mzMLb. The first is an mzMLb file whose intensity array is a Blosc-compressed dataset
(HDF5 filter 32001), for the Blosc read path of rawbridge_formats::hdf5fmt.

No Blosc encoder is needed (none is installed here, and hdf5plugin is not available offline):
the one chunk is blosc-decode 0.3.0's c-blosc reference chunk
(tests/fixtures/blosc_reference/lz4_shuffle_i4_365_bs400.blosc: LZ4, byte shuffle,
typesize 4, 365 int32 values, 400-byte blocks), stored verbatim with h5py's
write_direct_chunk under a filter pipeline that names Blosc (optional flag, so libhdf5
accepts the pipeline without the plugin). The m/z array is 0..364 as doubles.

In the second both arrays have the pipeline Blosc, Fletcher32: the m/z chunk is stored with
Blosc masked off (plain doubles and the checksum), the intensity chunk is the same Blosc chunk
and its checksum. libhdf5 reads the m/z array back below, which checks the checksum made here.

    python3 -I make_blosc_mzmlb.py <blosc-decode crate dir> <blosc.mzMLb> <blosc_fletcher32.mzMLb>
"""

import sys

import h5py
import numpy as np

crate, out, out_fletcher = sys.argv[1:4]
chunk = open(f"{crate}/tests/fixtures/blosc_reference/lz4_shuffle_i4_365_bs400.blosc", "rb").read()
n = 365
assert chunk[0] == 2 and chunk[3] == 4, "Blosc 1.x header, typesize 4"
assert int.from_bytes(chunk[4:8], "little") == n * 4, "365 int32 values"

xml = f"""<?xml version="1.0" encoding="utf-8"?>
<mzML xmlns="http://psi.hupo.org/ms/mzml" id="blosc" version="1.1.0">
  <cvList count="1">
    <cv id="MS" fullName="Proteomics Standards Initiative Mass Spectrometry Ontology" version="4.1.232" URI="https://raw.githubusercontent.com/HUPO-PSI/psi-ms-CV/master/psi-ms.obo"/>
  </cvList>
  <fileDescription>
    <fileContent>
      <cvParam cvRef="MS" accession="MS:1000579" name="MS1 spectrum" value=""/>
    </fileContent>
  </fileDescription>
  <softwareList count="1">
    <software id="mzdata" version="0">
      <cvParam cvRef="MS" accession="MS:1000799" name="custom unreleased software tool" value="mzdata"/>
    </software>
  </softwareList>
  <instrumentConfigurationList count="1">
    <instrumentConfiguration id="IC1">
      <cvParam cvRef="MS" accession="MS:1000031" name="instrument model" value=""/>
    </instrumentConfiguration>
  </instrumentConfigurationList>
  <dataProcessingList count="1">
    <dataProcessing id="dp">
      <processingMethod order="0" softwareRef="mzdata">
        <cvParam cvRef="MS" accession="MS:1000544" name="Conversion to mzML" value=""/>
      </processingMethod>
    </dataProcessing>
  </dataProcessingList>
  <run id="blosc" defaultInstrumentConfigurationRef="IC1">
    <spectrumList count="1" defaultDataProcessingRef="dp">
      <spectrum index="0" id="scan=1" defaultArrayLength="{n}">
        <cvParam cvRef="MS" accession="MS:1000579" name="MS1 spectrum" value=""/>
        <cvParam cvRef="MS" accession="MS:1000511" name="ms level" value="1"/>
        <binaryDataArrayList count="2">
          <binaryDataArray encodedLength="0">
            <cvParam cvRef="MS" accession="MS:1000523" name="64-bit float" value=""/>
            <cvParam cvRef="MS" accession="MS:1000576" name="no compression" value=""/>
            <cvParam cvRef="MS" accession="MS:1002841" name="external HDF5 dataset" value="spectrum_MS_1000514_double"/>
            <cvParam cvRef="MS" accession="MS:1002843" name="external array length" value="{n}"/>
            <cvParam cvRef="MS" accession="MS:1002842" name="external offset" value="0"/>
            <cvParam cvRef="MS" accession="MS:1000514" name="m/z array" value="" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
            <binary/>
          </binaryDataArray>
          <binaryDataArray encodedLength="0">
            <cvParam cvRef="MS" accession="MS:1000521" name="32-bit float" value=""/>
            <cvParam cvRef="MS" accession="MS:1000576" name="no compression" value=""/>
            <cvParam cvRef="MS" accession="MS:1002841" name="external HDF5 dataset" value="spectrum_MS_1000515_blosc"/>
            <cvParam cvRef="MS" accession="MS:1002843" name="external array length" value="{n}"/>
            <cvParam cvRef="MS" accession="MS:1002842" name="external offset" value="0"/>
            <cvParam cvRef="MS" accession="MS:1000515" name="intensity array" value="" unitCvRef="MS" unitAccession="MS:1000131" unitName="number of detector counts"/>
            <binary/>
          </binaryDataArray>
        </binaryDataArrayList>
      </spectrum>
    </spectrumList>
  </run>
</mzML>
""".encode()

with h5py.File(out, "w") as f:
    d = f.create_dataset("mzML", data=np.frombuffer(xml, dtype="i1"), chunks=(4096,), maxshape=(None,))
    d.attrs.create("version", np.bytes_("mzMLb 1.0"), dtype="S10")
    f.create_dataset("spectrum_MS_1000514_double", data=np.arange(n, dtype="<f8"))
    dcpl = h5py.h5p.create(h5py.h5p.DATASET_CREATE)
    dcpl.set_chunk((n,))
    # c-blosc's HDF5 filter values: filter rev 2, blosc rev 2, typesize, chunk bytes,
    # clevel, shuffle, compressor (1 = lz4)
    dcpl.set_filter(32001, h5py.h5z.FLAG_OPTIONAL, (2, 2, 4, n * 4, 5, 1, 1))
    space = h5py.h5s.create_simple((n,), (n,))
    ds = h5py.h5d.create(f.id, b"spectrum_MS_1000515_blosc", h5py.h5t.STD_I32LE, space, dcpl=dcpl)
    ds.write_direct_chunk((0,), chunk, 0)


def fletcher32(data):
    """H5_checksum_fletcher32: big-endian 16-bit words, sums modulo 65535 (0 only for all-zero data)."""
    s1 = s2 = 0
    for i in range(0, len(data), 2):
        s1 += int.from_bytes(data[i : i + 2].ljust(2, b"\0"), "big")
        s2 += s1
    fold = lambda s: (s % 65535 or 65535) if s else 0
    return (fold(s2) << 16 | fold(s1)).to_bytes(4, "little")


with h5py.File(out_fletcher, "w") as f:
    text = xml.replace(b"spectrum_MS_1000514_double", b"spectrum_MS_1000514_fletcher")
    d = f.create_dataset("mzML", data=np.frombuffer(text, dtype="i1"), chunks=(4096,), maxshape=(None,))
    d.attrs.create("version", np.bytes_("mzMLb 1.0"), dtype="S10")
    mz = np.arange(n, dtype="<f8").tobytes()
    for name, dtype, size, data, mask in (
        (b"spectrum_MS_1000514_fletcher", h5py.h5t.IEEE_F64LE, 8, mz, 1),
        (b"spectrum_MS_1000515_blosc", h5py.h5t.STD_I32LE, 4, chunk, 0),
    ):
        dcpl = h5py.h5p.create(h5py.h5p.DATASET_CREATE)
        dcpl.set_chunk((n,))
        dcpl.set_filter(32001, h5py.h5z.FLAG_OPTIONAL, (2, 2, size, n * size, 5, 1, 1))
        dcpl.set_fletcher32()
        space = h5py.h5s.create_simple((n,), (n,))
        ds = h5py.h5d.create(f.id, name, dtype, space, dcpl=dcpl)
        ds.write_direct_chunk((0,), data + fletcher32(data), mask)
with h5py.File(out_fletcher, "r") as f:
    assert (f["spectrum_MS_1000514_fletcher"][:] == np.arange(n)).all()
