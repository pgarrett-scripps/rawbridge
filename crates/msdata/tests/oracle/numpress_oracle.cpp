// Generates crates/numcodec/tests/data/numpress_vectors.txt from ProteoWizard's own
// MSNumpress implementation (pwiz/data/msdata/MSNumpress.cpp at ed8dc8a, Apache-2.0).
//
// Build (from a scratch directory holding a stub pwiz/utility/misc/Export.hpp that
// defines PWIZ_API_DECL as empty):
//   g++ -O0 -std=c++17 -I<stub> -I$PWIZ/pwiz/data/msdata \
//       numpress_oracle.cpp $PWIZ/pwiz/data/msdata/MSNumpress.cpp -o numpress_oracle
//   ./numpress_oracle > numpress_vectors.txt
//
// Every value is written as hexadecimal IEEE-754 bits so the Rust test can compare
// bit-for-bit. Only inputs whose double-to-integer conversions are well defined in C++
// are generated, so the vectors do not depend on compiler-specific behaviour.

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

#include "MSNumpress.hpp"

using namespace pwiz::msdata::MSNumpress;

static uint64_t state = 0x853c49e6748fea9bULL;
static uint64_t next_u64()
{
    uint64_t z = (state += 0x9e3779b97f4a7c15ULL);
    z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9ULL;
    z = (z ^ (z >> 27)) * 0x94d049bb133111ebULL;
    return z ^ (z >> 31);
}
static double unit() { return (next_u64() >> 11) * (1.0 / 9007199254740992.0); }

static uint64_t bits(double d)
{
    uint64_t b;
    std::memcpy(&b, &d, 8);
    return b;
}

static std::string hex_doubles(const std::vector<double>& v)
{
    std::string s;
    char buf[32];
    for (size_t i = 0; i < v.size(); i++)
    {
        std::snprintf(buf, sizeof buf, "%s%016llx", i ? "," : "", (unsigned long long)bits(v[i]));
        s += buf;
    }
    return s.empty() ? "-" : s;
}

static std::string hex_bytes(const unsigned char* p, size_t n)
{
    std::string s;
    char buf[4];
    for (size_t i = 0; i < n; i++)
    {
        std::snprintf(buf, sizeof buf, "%02x", p[i]);
        s += buf;
    }
    return s.empty() ? "-" : s;
}

static void linear(const char* name, const std::vector<double>& d, double fp)
{
    std::vector<unsigned char> enc(d.size() * 8 + 8);
    size_t n = encodeLinear(d.empty() ? nullptr : &d[0], d.size(), &enc[0], fp);
    std::vector<double> dec;
    if (n >= 12)
    {
        dec.resize(n * 2);
        size_t m = decodeLinear(&enc[0], n, &dec[0]);
        dec.resize(m);
    }
    std::printf("linear %s %016llx %s %s %s\n", name, (unsigned long long)bits(fp), hex_doubles(d).c_str(),
                hex_bytes(&enc[0], n).c_str(), hex_doubles(dec).c_str());
}

static void pic(const char* name, const std::vector<double>& d)
{
    std::vector<unsigned char> enc(d.size() * 8 + 8);
    size_t n = encodePic(d.empty() ? nullptr : &d[0], d.size(), &enc[0]);
    std::vector<double> dec(n * 2 + 1);
    size_t m = decodePic(&enc[0], n, &dec[0]);
    dec.resize(m);
    std::printf("pic %s 0000000000000000 %s %s %s\n", name, hex_doubles(d).c_str(), hex_bytes(&enc[0], n).c_str(),
                hex_doubles(dec).c_str());
}

static void slof(const char* name, const std::vector<double>& d, double fp)
{
    std::vector<unsigned char> enc(d.size() * 2 + 8);
    size_t n = encodeSlof(d.empty() ? nullptr : &d[0], d.size(), &enc[0], fp);
    std::vector<double> dec(n / 2 + 1);
    size_t m = decodeSlof(&enc[0], n, &dec[0]);
    dec.resize(m);
    std::printf("slof %s %016llx %s %s %s\n", name, (unsigned long long)bits(fp), hex_doubles(d).c_str(),
                hex_bytes(&enc[0], n).c_str(), hex_doubles(dec).c_str());
}

static void optimal(const char* name, const std::vector<double>& d)
{
    const double* p = d.empty() ? nullptr : &d[0];
    std::printf("optimal %s - %s %016llx,%016llx,%016llx,%016llx -\n", name, hex_doubles(d).c_str(),
                (unsigned long long)bits(optimalLinearFixedPoint(p, d.size())),
                (unsigned long long)bits(d.empty() ? 0.0 : optimalSlofFixedPoint(p, d.size())),
                (unsigned long long)bits(optimalLinearFixedPointMass(p, d.size(), 1e-4)),
                (unsigned long long)bits(optimalLinearFixedPointMass(p, d.size(), 1e-12)));
}

static std::vector<double> mz_series(size_t n)
{
    std::vector<double> v;
    double x = 100.0 + unit() * 300.0;
    for (size_t i = 0; i < n; i++)
    {
        v.push_back(x);
        x += (unit() < 0.7) ? unit() * 0.05 : unit() * 25.0;
    }
    return v;
}

static std::vector<double> intensity_series(size_t n, bool integral)
{
    std::vector<double> v;
    for (size_t i = 0; i < n; i++)
    {
        double r = unit();
        double x = (r < 0.15) ? 0.0 : std::exp(unit() * std::log(5e7));
        if (integral) x = std::floor(x);
        v.push_back(x);
    }
    return v;
}

int main()
{
    std::printf("# numpress vectors from pwiz MSNumpress.cpp at ed8dc8a (Apache-2.0)\n");
    std::printf("# kind name fixedPointBits dataBits encodedHex decodedBits\n");

    const std::vector<double> sample = {
        200.00018816645022000000, 0.0, 200.00043034083151000000, 0.0, 200.00067251579924000000, 0.0,
        200.00091469135347000000, 0.0, 201.10647068550810000000, 0.0, 201.10671554643099000000, 0.0,
        201.10696040795017000000, 0.0, 201.10720527006566000000, 0.0, 201.10745013277739000000,
        908.68475341796875000000, 201.10769499608537000000, 1266.26928710937500000000,
        201.10793985998967000000, 1258.11450195312500000000, 201.10818472449023000000,
        848.79339599609375000000, 201.10842958958708000000, 0.0, 201.10867445528024000000, 0.0,
        201.10891932156963000000, 0.0, 200, 0, 300, 1, 400, 10, 500, 100, 600, 1000};

    linear("sample", sample, 0);
    slof("sample", sample, 0);
    pic("sample", sample);
    optimal("sample", sample);

    const size_t sizes[] = {1, 2, 3, 4, 5, 17, 250, 500};
    for (size_t n : sizes)
    {
        std::vector<double> mz = mz_series(n);
        std::string name = "mz" + std::to_string(n);
        linear(name.c_str(), mz, 0);
        linear((name + "_fp1e5").c_str(), mz, 100000.0);
        double fp = optimalLinearFixedPointMass(&mz[0], mz.size(), 1e-4);
        if (fp > 0) linear((name + "_abs1e-4").c_str(), mz, fp);
        optimal(name.c_str(), mz);

        std::vector<double> in = intensity_series(n, false);
        name = "inten" + std::to_string(n);
        slof(name.c_str(), in, 0);
        slof((name + "_fp100").c_str(), in, 100.0);
        pic(name.c_str(), in);
        optimal(name.c_str(), in);

        std::vector<double> counts = intensity_series(n, true);
        name = "counts" + std::to_string(n);
        pic(name.c_str(), counts);
    }

    // retention times: regular grid with jitter, seconds
    std::vector<double> rt;
    for (size_t i = 0; i < 400; i++) rt.push_back(0.5 + i * 0.37 + unit() * 0.01);
    linear("rt400", rt, 0);
    optimal("rt400", rt);

    // all zeros and constant arrays
    std::vector<double> zeros(33, 0.0);
    pic("zeros33", zeros);
    slof("zeros33", zeros, 0);
    optimal("zeros33", zeros);
    std::vector<double> flat(9, 445.12);
    linear("flat9", flat, 0);

    // values that exercise every half-byte length in encodeInt, including negatives
    std::vector<double> ladder;
    double acc = 1000.0;
    for (int k = 0; k < 64; k++)
    {
        ladder.push_back(acc);
        double jump = std::pow(16.0, k % 8) * ((k & 8) ? -1.0 : 1.0) * 1e-5;
        acc += jump;
    }
    linear("ladder", ladder, 100000.0);
    std::vector<double> picladder;
    for (int k = 0; k < 31; k++) picladder.push_back(std::pow(2.0, k) - 1);
    pic("picladder", picladder);
    return 0;
}
